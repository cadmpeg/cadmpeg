# Creo Parametric `.prt` (PSB): Format Specification

> **License:** This document is released under [CC-BY-4.0](https://creativecommons.org/licenses/by/4.0/). Attribute to the cadmpeg project.

This specification covers the Creo Parametric and Pro/ENGINEER `.prt`, `.asm`,
and `.drw` variants. Creo files use the PSB (Pro/E Session Binary) container.

Record offsets, field widths, and endianness are also maintained as a machine-checked table in [`docs/layouts/creo.md`](../layouts/creo.md), generated from `docs/layouts/creo.toml`. That table is the canonical source for the numbers; the prose below carries the semantics. `cargo test -p cadmpeg-layout-tables` proves the two agree.

## 1. Container

A PSB file begins with an ASCII UGC header. The legacy persistence generation
uses an ASCII `P_OBJECT` body, either monolithic or followed by named sections.
The `#UGC:1` form has one header line followed by `NULL\n` and the
`#P_OBJECT <schema>\n` line. It has no `#-END_OF_UGC_HEADER` marker.
Later generations use a table of contents followed by named binary sections.

```text
#UGC:2 P ...
...
#-END_OF_UGC_HEADER\n
#UGC_TOC ...
#END_OF_TOC_HEADER\n
#<SectionName>\n <payload>
```

The header record `#- CMNM <hhh><name>` stores the model's common name. The
three ASCII hexadecimal digits give the name byte length. Trailing ASCII
spaces pad the counted field.
`hhh` is a three-digit ASCII hexadecimal byte count for `name`; padding after
those bytes is not part of the name. A common name is free text. It can be the
model filename, such as `widget.prt`, or a descriptive title, such as
`WIDGET BRACKET 40 MM`. A repeated or malformed `CMNM` record establishes no
common name.

Binary model-data sections store the model name in the named field
`e0 0a model_name\0`. Its value is a NUL-terminated UTF-8 string. One leading
`f1` framing byte may precede the string and is not part of the value. The
single-byte `e1` value is null. Outside the legacy ASCII layout, the first
nonempty, non-control-valued `model_name` field in section order is the root
model name. When no such field exists, a unique `CMNM` common name is the root
model name. A missing valid value leaves model identity undefined. The relation
model name is the root model name with a trailing `.prt` removed; a root model
name that contains any other `.` defines no relation model name.

Legacy ASCII sections can repeat `model_name` in separate scopes. In the legacy
ASCII layout, a unique `CMNM` common name is the root model name. Without one,
the `model_name` that the root `Solid` or `Sld_BasicData` object owns is the
root model name. A `model_name` below the root `P_object` names a model that the
file depends on, and does not name the file. Where neither model root owns a
name, the first nonempty value outside `P_object` other than the `NULL`
placeholder in source order is the root source identity. A manufacturing file,
whose version line has the type `MFG_ASSEM` or `MFG_ASSEM/<subtype>`, can hold
no model root. If all values below its `P_object` are one name, that name is the
root source identity: it names the assembly that holds the manufacturing process.
Other scoped values remain separate model references. Relation
evaluation uses the stricter unique-root resolver and does not use this
fallback when those references conflict.

In the legacy ASCII layout, the byte immediately after
`#-END_OF_UGC_HEADER\n` begins `#P_OBJECT <schema>\n`. `schema` is one or more
ASCII decimal digits. The object ends with `#END_OF_P_OBJECT`, followed
immediately by `\n#Pro/ENGINEER`. These header-adjacent start, end, and banner
markers together select the legacy ASCII layout. The same marker bytes later
in a payload do not select the layout. The banner's `Version <release>`,
`Release <release>`, and `Release<release>` forms store the product release.
A banner without one of these forms has no product release token. Legacy ASCII
data uses `@<name>` field declarations and ASCII value rows. It can continue as
one object or use an undecorated named-section directory.

The named-section form stores its directory after the product banner:

```text
@Toc <toc-id> 0
0 <toc-id> ->
@entry <entry-id> 10
1 <entry-id> [<capacity>]
2 <entry-id> <name> <offset-hex> <stored-length-hex> 0 <version>###...
```

`#` bytes pad each entry row. A row containing only padding is unused. Each
section offset is relative to the first byte of the `#Pro/ENGINEER` banner.
The field before `version` is zero, and `version` is ASCII decimal. The stored
length includes the `#<name>\n` header. A populated entry is valid only when
its computed offset contains that exact header and its stored extent is inside
the file. Valid directory entries are authoritative and ordered by their
computed offsets. A monolithic legacy body has no named sections; its outer
`END_OF_P_OBJECT` and `END_OF_UGC` markers are framing, not sections.

A legacy ASCII file can store its body as Unix `compress` streams, with the
framing that a binary section payload uses (below) and flags `90`: block mode
and a maximum code width of 16 bits. The outer object, the banner, and the
directory stay plain text. The body has one of two forms:

- In a file with a directory, the stored extent of an entry is one stream. The
  stream holds the complete section, with its `#<name>\n` header. The stored
  length is the length of the stream. The directory does not store the expanded
  length. `#END_OF_UGC\n` follows the last section as plain text.
- In a file without a directory, one stream starts at the byte after the banner
  line and extends to the end of the file. It holds the complete body with its
  `#END_OF_UGC\n` line.

The reader replaces each stream by its expansion and reads the result as a file
that stores plain text. The source offsets that it records for such a file are
offsets in the expanded image. A stream that is not valid, or that expands to
bytes without the header of its directory entry, keeps its stored bytes, and
the reader gives it up as a `compressed-section` part (§10). For a file without
a directory, the part is the body.

The outer object and each named ASCII attribute section define independent
attribute-ID scopes. An ASCII attribute scope contains these line records:

```text
@<name> <attribute-id> <type-code>
<depth> <attribute-id> <payload>
$<continued-payload>
```

The declaration binds its decimal attribute identifier to a name and decimal
type code in the current scope. A value row stores a decimal object-tree depth,
a locally declared attribute identifier, and the remaining bytes of the line
as its payload. A `$` row continues the immediately preceding value row; a
`$`-prefixed line in any other context is not a continuation record. Attribute
identifiers can be reused in another scope. Named sections with a byte payload
that does not begin with an attribute declaration do not use this line grammar.

Type 0 stores object nodes. `->` and an empty payload are distinct non-null
object forms, and `NULL` is the null form. A positive dimension header stores an
object array. Its direct elements are the following rows at depth one greater
with the same attribute identifier; element subtrees can contain rows at still
greater depths. An array with direct element rows is complete when their count
equals the product of the extents. An array header without element rows stores
no elements for every array type. The extents alone supply no default values.

Within one attribute scope, a row at depth `d > 0` is owned by the most recent
preceding type-0 row at depth `d - 1`. A row at depth zero has no parent. A new
row at a depth closes the prior node at that depth and all of its deeper
descendants. This parent relation applies independently of the row's value
type.

A type-1 scalar payload is a signed decimal 32-bit integer. A type-1 array uses
the positive decimal extent header, continuation rows, comma separators,
terminal-comma rule, and `n*value` run-length form defined below for type 2,
with signed decimal integers in place of compact reals. A one-element `[1]`
array can instead store its integer in the immediately following value row at
depth one greater and with the same attribute identifier. When it stores
element rows, the sum of run counts must equal the product of the extents.

A type-2 scalar payload is one through sixteen uppercase hexadecimal digits.
The digits are the most-significant nibbles of an IEEE-754 binary64 bit word.
Missing low nibbles are zero. A terminal `R` instead repeats the last written
nibble through the low end of the word. Thus `3FF` is `3FF0000000000000` and
`40396R` is `4039666666666666`. Only finite decoded values are semantic reals.

A type-2 array header is one or more positive decimal extents written as
`[d0][d1]...`. Immediately following `$` rows store its linear element sequence
as comma-separated compact-real tokens. A token `n*H` repeats compact real `H`
`n` times. A terminal comma before the line break adds no element. The sum of
run counts must equal the product of the extents. A one-element `[1]` array can
instead store its compact-real token in the immediately following value row at
depth one greater and with the same attribute identifier. A sequence of
element rows with a run count different from the extent product is incomplete.

Type 3 stores a nullable byte-string scalar. The exact token `NULL` is null;
all other payloads, including an empty payload, are stored byte strings. Type 4
stores its complete scalar payload as a byte string; `NULL` has no special
meaning for type 4. Neither type uses continuation rows.

Type 6 uses the type-2 compact-real scalar and array grammar.

Types 5, 7, 9, and 11 store unsigned decimal 32-bit scalars. Their arrays use
the positive decimal extent headers, `$` continuation rows, comma separators,
terminal-comma rule, and `n*value` run-length form defined for type 1. The sum
of run counts must equal the product of the extents. A one-element `[1]` array
can instead store its unsigned decimal value in the immediately following row
at depth one greater and with the same attribute identifier. A header without
element rows stores no default values.

A type-10 scalar stores the remaining line payload as a byte string. The exact
token `NULL` is a null string, while an empty payload is a stored zero-length
string. The payload has no in-band character-set selector or normalization
marker; its byte sequence is authoritative. ASCII and UTF-8 payloads are UTF-8
text. The other string payloads (type 3, type 4, and type 10) of one
persistence stream share one character set. That set is EUC-JP when each such
payload is a complete EUC-JP sequence and at least one payload holds two or
more consecutive kana. Without that proof the payload stays a byte string.

A type-10 array header is one or more positive decimal extents. The first
extent gives the number of direct string elements. Later extents do not
multiply the element-row count. The direct elements are the following rows at
depth one greater with the same attribute identifier. Each direct row stores
one scalar type-10 value. An incomplete array retains its declared dimensions
and present elements; missing rows do not supply default strings.

In legacy ASCII geometry persistence, `Sld_VisGeom.active_geom.srf_array` is
the visible surface-row namespace and `Sld_NonVisGeom.inactive_geom.srf_array`
is the non-visible namespace. The direct elements of each complete array are
the rows. A complete row has one scalar child for each of `geom_type`,
`geom_id`, `feat_id`, `boundary_type`, `next_geom_ptr`, and `orient`. The `geom_type` values `0x22`, `0x24`, `0x25`, `0x26`, `0x28`, `0x29`, `0x2a`,
`0x2b`, and `0x2c` select plane, cylinder, cone, torus-or-sphere, spline,
fillet, linear-extrusion, surface-of-revolution (`srf_rev`), and
tabulated-cylinder families, respectively; `0x2a` and `0x2c` select the same
linear-extrusion family. A row is complete only when `boundary_type` is a
defined surface-boundary value (`-1` maps to binary `0xf6`) and `orient` is `1`
or `-1`.

A plane or cylinder row in either surface namespace has one direct
`srf_prim_ptr(plane)` or
`srf_prim_ptr(cylinder)` child of the matching family. Its complete `local_sys`
type-2 array has dimensions `[4][3]` and twelve scalar slots in row-major
order. Columns zero, one, and two are the first radial direction, second
radial direction, and normal or axis; slots nine through eleven are the model
origin. The three directions form a right-handed orthonormal frame. A
cylinder also has one positive finite scalar `radius`. A missing, repeated,
incomplete, non-finite, non-positive, or conflicting field leaves the bounded
row and prototype native.

A legacy ASCII cone row in either surface namespace has one direct
`srf_prim_ptr(cone)` child. Its
complete `local_sys` type-2 array has dimensions `[4][3]` and twelve scalar
slots in row-major order. Columns zero, one, and two are the reference
direction, transverse support direction, and signed axis direction; slots nine
through eleven are the apex. The three directions form a right-handed
orthonormal frame. Its unique scalar `half_angle` is finite, nonzero, and has
absolute value in `(0, pi/2)`. A positive angle selects column two as the axis;
a negative angle selects its negation. The carrier is circular with zero apex
radius, unit radial ratio, and the absolute half-angle. For a negative angle,
the reference direction does not change, so the transverse direction reverses
with the axis. The source `u` and `v` parameters are therefore both negated when
they are mapped into that positive-angle frame. A missing, repeated,
incomplete, non-finite, zero, out-of-range, or conflicting field leaves the
bounded row and prototype native.

A legacy ASCII torus-or-sphere row has one direct `srf_prim_ptr(torus)` child.
Its complete `local_sys` type-2 array has dimensions `[4][3]` and twelve
row-major scalar slots. Columns zero, one, and two are the reference direction,
transverse support direction, and axis; slots nine through eleven are the
model-space center. The three directions form a right-handed orthonormal
frame. Its `radius1` and `radius2` fields are finite, with `radius1 >= 0` and
`radius2 > 0`. A positive `radius1` defines a torus with major radius
`radius1` and minor radius `radius2`; exact `radius1 = 0` defines a sphere of
radius `radius2` at the stored center. A missing, repeated, incomplete,
non-finite, negative `radius1`, non-positive `radius2`, or conflicting field
leaves the row and prototype native.

A body-section header is `#<name>\n`. The first header follows the TOC's
newline. Later headers follow either the text delimiter `#\n` or the PSB
compound-close byte `f1`. An `f1 #<name>\n` boundary is a section boundary only
when the initial TOC lists `<name>` as a section entry. Section names are
complete printable runs. ND-layout section names may include an
`ND:0:<Name>:N` decoration or a `ModelView#N` suffix.

The ordered section directory stores each validated section's normalized name,
raw decorated name, semantic role, header offset, and byte length. It enumerates
decoded and opaque model data, auxiliary assets, and the thumbnail without
interpreting payload bytes as additional directory entries.

`#UGC_TOC 2 <count> <row-width> ...` is followed by `<count>` fixed-width ASCII
rows. An ordinary row begins with `<name> <offset-hex> <stored-length-hex>`.
Offsets are relative to the byte after `#-END_OF_UGC_HEADER\n`; stored lengths
include the `#<name>\n` section header. A `ModelView` row inserts its decimal
view identifier before the offset and has raw section name
`ModelView#<identifier>`. The identifier can instead be part of the row's
first field as `ModelView#<identifier>`, with no separate identifier field.
`NEXT_TOC_ENTRY` identifies another TOC block and is
not a body section. Every TOC-derived entry is valid only when its computed
offset contains the matching section header and its stored extent is inside the
file. Valid TOC entries are the authoritative section directory; delimiter
scanning is the fallback when no TOC entry validates.

The count and row width bound a TOC without an `#END_OF_TOC_HEADER` marker.
The next ordinary TOC field after the stored length is the hexadecimal
expanded payload length. It excludes the section header. The following
decimal producer declaration does not select a persistence layout. Additional
row fields and `#` padding do not change the section extent. A continuation
TOC uses the same header-relative offset base as the first TOC; its own
position does not become a new base.

The two trailing hexadecimal checksum fields of a version-2 TOC row cover
the stored payload after the section header. They include the compression
magic bytes when present. Start two unsigned 16-bit accumulators at zero.
For each payload byte, add the byte to the first accumulator, then add the
first accumulator to the second. Both additions wrap modulo 65536. The
first checksum field stores the first accumulator; the second stores the
second accumulator. These checksums do not validate an expansion.

A section payload beginning `1f 9d <flags>` uses Unix `compress` LZW framing.
The low five flag bits give the maximum code width from 9 through 16; bit 7
enables block mode. In block mode, code 256 clears the dictionary. Without
block mode (for example `1f 9d 10`), code 256 is the first dynamic dictionary slot.
The initial dictionary contains the 256 one-byte values in slots `0` through
`255`. The initial code width is nine bits. The next free slot is `256` in a
non-block stream and `257` in a block-mode stream because block mode reserves
`256` for the clear code. A decoded code adds one dictionary entry after the
first code in a block; the reader increases the width from `w` to `w + 1`
before the first code that requires a value above `(2^w)-1`. Codes are packed
least significant bit first in code-width-sized byte blocks. Block alignment
resets when the code width increases or, in block mode, a clear code resets it
to nine. The first code must be a literal in `0..255`. An undefined code
invalidates the expansion, including any partial output. Expansion is valid
only when the complete code stream is valid and the output length equals the
TOC expanded-length field. A magic prefix alone does not validate an expansion.
For model-data sections, the expanded payload begins
directly with its PSB named record. `THMB_IMG_MAIN` is an auxiliary exception:
its expanded payload contains the JPEG payload and is identified by the
`FF D8 FF` marker.

The reader gives up a section whose expansion is not valid, or whose declared
expanded length is over a decode bound, as a `compressed-section` part over the
stored section (§10). The section record retains the bytes, so the part keeps
only their length and digest.

PSB does not use the Parasolid neutral-binary encoding. Parasolid terminology may describe some geometric concepts, but it does not define PSB byte semantics.

### 1.1 Layout families

| Layout       |            Section count | Geometry representation                                               |
| ------------ | -----------------------: | --------------------------------------------------------------------- |
| Legacy ASCII |            0 or multiple | ASCII attribute persistence, optionally partitioned into named sections. |
| ND           | approximately 40 or more | Dense PSB rows in `VisibGeom`, including `srf_array` and `crv_array`. |
| DEPDB        |         approximately 12 | Sparse PSB views and feature/section records.                         |

The outer layout discriminator is the first record in `DEPDB_DATA`. A
`DEPDB_DATA` payload that begins with `e0 00 p_dep_db\0 e3` is a DEPDB layout.
Names of embedded records may carry an `ND:` decoration; that decoration does
not change the outer layout. An `ND:` decoration on an outer section identifies
an ND layout. The complete header-adjacent `P_OBJECT` framing identifies the
legacy ASCII layout. A file with none of these discriminators is an unknown
layout. Section cardinality is descriptive and does not select a layout.

#### ND release declarations

The binary-generation product banner is an ASCII line between
`#-END_OF_UGC_HEADER\n` and the first TOC. Its form is
`#Creo  TM  <release>  <copyright-text> <build>\n`. The release token can be
a dotted value or an integer. The final dotted numeric token is the build
declaration. Banner length is variable; the first TOC does not have a fixed
file offset.

These ND header forms use the same section-directory grammar. The token after
`#UGC:2` is the model kind: `PART`, `PART/SHEETMETAL`, or `ASSEMBLY`. The two
fields in the third column are the first two decimal tokens after the model
kind. They are producer declarations, separate from the banner's release and
build tokens. The first declaration increases with the build within a release,
and the second is constant within a release. The four decimal tokens in the
fourth column follow them. The last column holds the next two declarations:
the first is constant within a release, and the second increases with the
build.

| Release token | Build token | First two kind tokens | Intervening tokens | Following two decimal declarations |
| --- | --- | --- | --- | --- |
| `7.0` | `7.0.12.0` | `1986 1560` | `800 1 1 15` | `3800 2023154` |
| `8.0` | `8.0.12.0` | `2014 1660` | `800 1 1 15` | `3900 2024325` |
| `9.0` | `9.0.12.0` | `2083 1760` | `800 1 1 15` | `4000 2025304` |
| `10.0` | `10.0.2.0` | `2149 1860` | `800 1 1 15` | `4100 2023294` |
| `10.0` | `10.0.11.0` | `2239 1860` | `800 1 1 15` | `4100 2026024` |
| `11.0` | `11.0.9.0` | `2420 1960` | `800 1 1 15` | `4200 2026123` |
| `12` | `12.4.1.0` | `2562 2120` | `802 1 1 15` | `4300 2025183` |
| `12` | `12.4.5.0` | `2602 2120` | `800 1 1 15` | `4300 2026183` |
| `13` | `13.4.2.0` | `2794 2280` | `800 1 1 15` | `4400 2026283` |

The banner and producer declarations do not replace the layout discriminators.
An ND directory can decorate the outer model, unit-system, and
trail sections and leave `VisibGeom`, `AllFeatur`, and `FeatDefs`
undecorated. A `ModelView` identifier uses either TOC spelling and the
`#<identifier>` section-name suffix. Its magnitude does not change the extent
grammar.

`IdsGenAllRepsDb` and `IdsGenSimpRepDb` are additional section names in the
Creo 8 through 13 ND forms. `SldRegenRevInfo` is an additional section name in
the Creo 10 through 13 ND forms. These entries use the same stored-length,
expanded-length, and header-relative offset rules. Their presence does not
change the material-geometry namespace or select DEPDB.

`MdlStatus` can contain the named byte-string field
`e0 03 Proe_version\0` followed by a NUL-terminated `Version <token>` value.
Such a value belongs to its stored record. It can differ from the outer Creo
banner and is not a current product-release discriminator.

### 1.2 Section map

| Section                          | Contents                                                                                                             |
| -------------------------------- | -------------------------------------------------------------------------------------------------------------------- |
| `VisibGeom`                      | Visible PSB geometry. ND files store dense geometry rows here.                                                       |
| `NovisGeom`                      | Invisible and construction PSB geometry.                                                                             |
| `AllFeatur`                      | Feature rows, generated-entity tables, affected-geometry identifiers, feature references, and DEPDB section recipes. |
| `FeatDefs`                       | Feature definitions, section recipes, placement records, outlines, dimensions, and saved section entities.           |
| `Geomlists`                      | Body-count and quilt-discriminator fields.                                                                           |
| Legacy ASCII `Sld_GeomDepend`    | The `first_quilt_ptr` quilt-discriminator field in the persistence object tree.                                      |
| `ActDatums`                      | Active datum-plane and datum-cylinder geometry under `act_datum_geoms → srf_array`.                                  |
| `DEPDB_DATA`                     | Physical persistence root. Geometry-looking labels do not establish visible-namespace ownership. |
| `FamilyInf`                      | Family-table driver pointer for configurations.                                                                      |
| `MdlRefInfo`                     | Model-space reference entities, including finite line endpoints.                                                     |
| `NeuPrtSld` and display sections | Material, appearance, display, and tessellation data.                                                                |
| `THMB_IMG_MAIN`                  | JPEG thumbnail. Its raw payload begins with `FF D8 FF` or uses Unix-compress framing; after expansion, bytes from the `FF D8 FF` marker through the payload end are the JPEG payload. It does not contain model geometry. |

The non-RGB scalar fields of a binary `color_tab` appearance row are
`ambient`, `diffuse`, `specular`, `spec_coef`, `transmission`, and
`reflection`; the three-component `highlight` vector is a separate field.
Compact scalar meanings are qualified by their field. In the `diffuse`
field, `0f` represents `1`; in `transmission`, `18` represents `0`.
These assignments do not define the same bytes in other fields. Within a
complete three-component highlight vector, `e5` repeats the preceding
component twice, including when that component is nonzero. A scalar's value
does not establish an appearance-to-face binding or a surface side.

A binary `color_rgb f8 03` field contains three logical RGB channels. In
this field, `0f` represents `1` and `18` represents `0`. `e4` emits one more copy of the preceding
logical channel; `e5` emits two more copies. A replay requires a predecessor
and cannot exceed the three-channel field. The following appearance
component cannot complete a missing RGB channel. Preserve each physical
token even when it emits more than one channel.

`color_tab` in the `colors` object of `NeuPrtSld` is an object array:
`f8 <count> f7 <class> fb`. The count includes the named prototype.
The prototype stores these fields in order:

```text
e2 e0 02 color_rgb\0 f8 03 <rgb>
e0 02 ambient\0 <scalar> e0 02 diffuse\0 <scalar>
e0 02 specular\0 <scalar> e0 02 spec_coef\0 <scalar>
e0 02 transmission\0 <scalar> e0 02 highlight\0 f8 03 <vector>
e0 02 reflection\0 <scalar>
e0 00 bump\0 e1 e0 00 decal\0 e1 e0 00 texture\0 e1
```

`f1 f7 <class>` introduces the second row. Positional rows store `e2`
and the same values without field labels or vector counts. A nonempty
`bump`, `decal`, or `texture` body is outside this grammar. `colors e1`
states a null color object. Scalar forms that store IEEE bytes use their
§2.3 values. RGB `0d` remains unresolved (TP-16). A known channel
must be in `[0, 1]`. A black color with three explicit zero channels, such as
`18 e5`, is a color. An unresolved channel supplies no default. Non-RGB constants keep
their field-qualified meanings above.

### 1.3 Units

`_principal_sys_units_id` is a complete compact integer that identifies the
active coordinate unit system. All declarations must agree on the complete
integer value. Declarations are scanned from section bodies (excluding section
headers, thumbnails, and raw compressed bodies); sections with a known role
decide first, and opaque sections are consulted under the same agreement rule
only when no known-role section declares a unit. A two-byte selector is not identified by its first byte alone.
When the length unit is unread, transferred geometry uses millimetres and
reports `geometry.length-unit-assumed`.

| Value | Unit system                         |
| ----: | ----------------------------------- |
|  `50` | centimeter-gram-second (`CGS`)      |
|  `51` | millimeter-Newton-Second (`mmNs`)   |
|  `54` | inch-pound-mass-second (`inLbmS`)   |
|  `55` | millimeter-Kilogram-Second (`mmKs`) |

Binary selector `50` stores model lengths in centimeters. Multiply stored
lengths by `10` to obtain canonical millimeters.

A model-local custom system has an `_id` which the active selector can reference.
Its `unit_names` and `_unit_ids` arrays identify the component unit names and
model-local object references. These references are not public API unit-enum
ordinals. A custom system's display name does not establish its length scale.

Binary selector `54` stores model lengths in inches. The neutral model
converts every stored length, coordinate, distance, radius, linear tolerance,
length-bearing Boolean-operation tolerance, and length-bearing parameter to
millimeters by multiplying it by `25.4`.
Surface and curve parameter coordinates use the same conversion on each
length-valued parameter axis; angular and dimensionless parameters are
unchanged.
This includes model-space origins and distances carried by feature motions,
explicit pattern centers, procedural construction vectors and origins, and
procedural cache fit tolerances; unit vectors, angles, scale factors, and
parameter intervals are unchanged.

In legacy ASCII persistence, the unique type-10 `principal_sys_units` scalar
identifies the active system. `millimeter Newton Second (mmNs)` stores lengths
in millimeters. `Inch lbm Second (Pro/E Default)` stores lengths in inches, so
lengths are multiplied by `25.4` for canonical millimeters. An absent,
repeated, differently typed, continued, or unrecognized scalar does not select
a coordinate unit system.

When that scalar is absent, one complete `unit_arr` object array can select the
legacy length unit. Its first direct element is the active length record. That
record has one `unit_type` scalar equal to `0`, one nonempty UTF-8 `name`, and
one finite positive `factor` scalar. `factor` is the number of inches in one
stored length unit; the canonical length scale is `25.4 * factor` millimeters.
Every direct element must be a complete `unit_arr` object, and the array and
all three selected fields must be unique. A missing, repeated, incomplete,
non-finite, or conflicting record does not select a coordinate unit system.

When the binary selector names no supported system and no legacy ASCII unit
record is present, an expanded `UnitSystemDef_L03` section supplies the active
length scale. Its `string_xar` name table supplies the length unit named by the
string after `Offset` (`mm`, `cm`, `m`, `in`/`inch`, `ft`/`foot`, or
`um`/`micron`), and its ten-scalar `double_xar` heap supplies the scale: the
first scale-offset pair's first value is metres per stored length unit,
compared as millimetres (`metres * 1000`). When both readings are present and
disagree beyond a relative tolerance of `1e-9`, the stored heap scale is kept
as the active scale and the disagreement is reported
(`geometry.length-unit-assumed` for geometry, and `pmi.length-unit-assumed`
for PMI lengths), naming both the length name and the stored scale. When only
one reading is present it selects the scale. Known scales 1, 10, and 25.4
select mmNs, CGS, and inLbmS; another finite positive scale selects a legacy
length scale. A missing, non-finite, or non-positive heap value with no known
length name selects no system.

Unit-definition records can include inactive units. `history_scale` is a version/history array and does not scale coordinates.

## 2. PSB primitive encoding

### 2.1 Compact integers

| Bytes       | Meaning                                                    |
| ----------- | ---------------------------------------------------------- |
| `00..7f`    | One-byte direct integer.                                   |
| `80..bf XX` | Two-byte big-endian integer: `((head - 0x80) << 8) \| XX`. |
| `c0..ff`    | Control or special-token range on typed paths.             |

In a counted integer array of a surface prototype, and in the bare integers of its positional replay, `e4`, `e5`, and `e6` repeat the integer before them one, two, or three times, and `e7 <count>` repeats it that many times. `tan_cond f8 02 00 e4` states the integers 0 and 0.

Reference identifiers use a narrower grammar in `crv_array` suffixes, DEPDB suffixes, and terminator validation:

| Bytes       | Meaning                                                  |
| ----------- | -------------------------------------------------------- |
| `00..7f`    | Identifier in `[0, 127]`.                                |
| `80..bf XX` | Canonical two-byte identifier with value at least `128`. |
| `c0..ff`    | Invalid reference-identifier start byte.                 |

`srf_array` row fields use the compact integers of the first table, and a `c0..df` head starts the packed tier of §3. The two value bytes of a packed `c0..df XX YY` field are raw big-endian integer bytes and may equal `e3` (the compound-close token byte).

In `crv_array` positional row headers and topology suffixes, the curve and generator identifiers and the face, successor-edge, and reference-geometry fields also accept the packed tier `c0..df XX YY` for values at least `0x4000`; a packed value below `0x4000` is not a canonical identifier.

Curve-row linkage links (§4.1) have a separate link lane. In addition to the two compact-integer tiers above, a `<compact-link>` accepts the packed `c0..df XX YY` form (3 bytes, value `((head - 0xc0) << 16) | (XX << 8) | YY`), the extended `ea XX YY ZZ` form (4 bytes), and the extended `eb XX YY ZZ WW` form (5 bytes). These extended forms are valid only in that linkage lane and are not generic compact integers. The linkage check uses only the extent of each link; the value bytes of the `ea` and `eb` forms are opaque linkage identifiers (GS-39). A linkage `<count>` after `f8` is a compact integer from the first table.

In `segtab`, `order_table`, and `ent_tab`, bytes `c0..ff` are single-byte null sentinels. `f6` does not begin a two-byte compact integer in those lanes.

### 2.2 Structural tokens

| Token                | Meaning                                                 |
| -------------------- | ------------------------------------------------------- |
| `e0 <type> <name>\0` | Named-record header.                                    |
| `f8 <count>`         | Array opener.                                           |
| `f9 <ndim> <count>`  | Count-bounded scalar body.                              |
| `f7 <id>`            | Entity reference.                                       |
| `fb`                 | Array close.                                            |
| `e2`                 | Nested compound-body opener or continuation.            |
| `e3`                 | Compound close or row terminator, depending on context. |
| `e1 e3`              | Short `crv_array` row terminator.                       |
| `e1 f2 e3`           | Short `crv_array` row terminator with `f2` marker.      |
| `e1 f5 05 f6 e3`     | Long `crv_array` row terminator.                        |
| `e1 f5 05 f6 f2 e3`  | Long `crv_array` row terminator with `f2` marker.       |

### 2.3 Scalar tokens

PSB scalar forms reconstruct IEEE-754 `double` bytes.

#### Three-byte IEEE-fill form

`<prefix> XX YY` reconstructs a double from `(byte0, XX, fill...)`.

| Prefix | `byte0` | Fill                  |
| ------ | ------- | --------------------- |
| `29`   | `3F`    | `YY` repeated 6 times |
| `2a`   | `3F`    | `YY 00 00 00 00 00`   |
| `2e`   | `40`    | `YY` repeated 6 times |
| `2f`   | `40`    | `YY 00 00 00 00 00`   |
| `42`   | `BF`    | `YY` repeated 6 times |
| `43`   | `BF`    | `YY 00 00 00 00 00`   |
| `47`   | `C0`    | `YY` repeated 6 times |
| `48`   | `C0`    | `YY 00 00 00 00 00`   |

Examples: `2f 43 00 = 38.0`, `2f 20 00 = 8.0`, `48 22 00 = -9.0`, `29 eb 33 = 0.85`.

#### Seven-byte DICT form

`<prefix> <tail6>` uses the prefix to select the first two IEEE bytes and uses the six tail bytes as the mantissa tail. In the positive DICT lane:

```text
byte1 = (prefix - 0x8B) & 0xFF
byte0 = 0x3F when byte1 >= 0x80, otherwise 0x40
```

Prefixes `4b..59` select the first two IEEE bytes from this table instead:

| Prefix   | First two IEEE bytes |
| -------- | -------------------- |
| `4b`     | `3fb0`               |
| `4c`     | `3fb1`               |
| `4d`     | `3fb5`               |
| `4e..53` | `3f72 + prefix`      |
| `54..57` | `3f73 + prefix`      |
| `58..59` | `3f74 + prefix`      |

Known prefixes include `71→3F E6`, `74→3F E9`, `76→3F EB`, `81→3F F6`, `8b→40 00`, `90→40 05`, `91→40 06`, `a1→40 16`, `a2→40 17`, and `b7→3F E4`. The negative saved-spline tangent form `b3` maps to `BF E0`. In the `var_arr` coordinate lane, `d7` is the sign counterpart of `90` and maps to `C0 05 <tail6>`.

The `var_arr` coordinate lane also defines the sign pairs
`7e→3F F3`/`c6→BF F3`, `7f→3F F4`/`c7→BF F4`,
`80→3F F5`/`c8→BF F5`, and
`97→40 0C`/`dd→C0 0C`. Each prefix is followed by the remaining six IEEE
bytes. The defined negative DICT members are
`a7..ac→BF D3..D8`, `ae→BF DA`, `b3→BF E0`, `bd→BF EA`, `c3→BF F0`,
`c6..ce→BF F3..FB`,
`d0→BF FE`, `d2→C0 00`, `d4→C0 02`, `d6→C0 04`, `d8→C0 06`,
`da→C0 08`, and `de→C0 10`. Prefix `d5` instead
uses the lane-specific negative sub-unit form and reconstructs
`BF <tail6> 00`. The positive sub-unit form `4f <tail6>` reconstructs
`3F <tail6> 00`. Its eight-byte world-coordinate form `2d <tail7>`
reconstructs `40 <tail7>`, and its sign counterpart `46 <tail7>` reconstructs
`C0 <tail7>`; the saved-section coordinate lane reads the pair the same way. Its `19 <tail7>`, `32 <tail7>`, `37 <tail7>`, and
`41 <tail7>` forms reconstruct `3F <tail7>`. The unresolved `00 XX YY` and
`34 XX YY` forms occupy three bytes; the unresolved `01 XX YY ZZ` form
occupies four.

Lane-specific seven-byte forms include `6a <tail6>` for positive IEEE with leading byte `40` and implicit trailing `00`; `9e <tail6>` and `a3 <tail6>` for positive and negative forms paired with the section-local `46` cache; `b9`, `d1`, `d3`, `de`, and `df` for negative sub-unit forms with leading byte `BF`; and `41`, `4b`, `66`, `67`, `68`, `77`, and `82..8f` for positive sub-unit forms with leading byte `3F`. A paired form finds exactly one distinct `46 <byte1> <tail6>` token with the same six-byte tail and reconstructs `40 <byte1> <tail6>` for `9e` or `C0 <byte1> <tail6>` for `a3`. Duplicate copies of one token do not add a candidate; differing `<byte1>` values leave the paired scalar unresolved.

In positional surface and curve row lanes, `71 <tail6>` is a seven-byte
sub-unit form reconstructed as `3F <tail6> 00`. In named scalar lanes, `71`
occupies eight source bytes and reconstructs as `3F <tail7>`.
In a positional surface row, `a0 <tail6>` is the negative DICT form
`C0 15 <tail6>`.
The positional surface-row lane defines the same-tail sign pair
`73→3F E8` and `bb→BF E8`. Its `a7 <tail6>` form reconstructs
`BF D3 <tail6>`.
The positional surface-row lane maps `d1`, `d3`, `de`, and `df` to IEEE
prefixes `3F FF`, `40 01`, `40 10`, and `40 11`, respectively.
In that lane, `92 <signed-i48>` and `da <signed-i48>` store an exact signed
six-byte big-endian integer and convert it directly to a finite scalar.

Each record grammar defines the DICT lane for its scalar slots. A decoder must not apply DICT sign rules across unrelated record grammars. A seven-byte opaque span without an owning scalar production does not establish a signed-DICT value. The first directrix-coordinate negative-DICT range begins at `a5`; the second-coordinate negative-DICT range begins at `a4`. Prefix `a4` does not acquire a first-coordinate value from the second-coordinate rule.

#### World-coordinate tokens

World-coordinate tokens normally occupy eight bytes. Their final seven bytes hold the IEEE mantissa and low exponent. In the chart bounds, outline corners and local-system origin of positional plane, cylinder and cone rows, `2d <tail7>` reconstructs `40 <tail7>` and `46 <tail7>` reconstructs `c0 <tail7>`, the same signs as in `crv_array` pcurve bodies (§4.1). A field-specific compact world lane stores a negative coordinate as `2d <tail6>`, reconstructed as `C0 <tail6> 00`. The enclosing field frame distinguishes the seven-byte and eight-byte forms; the surface family does not.

#### Constants and cache references

`0d` encodes negative one, `0f` and `e6` encode zero, and `e4` encodes one. In row and `f9` scalar lanes, `e8 00` encodes standalone `1.0`; other contexts use a different selector grammar. `18 <index>` indexes a raw section-local `46` cache. Build that cache by scanning the raw section bytes, including `46` values that occur within other token tails. The standalone-zero test is local to the enclosing scalar lane: `18` followed by the first byte of a scalar form defined in that lane encodes zero, and the following byte begins a new token. A prefix defined only by another lane remains a compact cache index. A byte `c0` through `ff` in that position is the index itself, although it opens no compact integer elsewhere. The positional row lane additionally defines `0e` as negative one half; the positional surface-row lane additionally defines `73`, `92`, `a0`, `bb`, and `da`. In a saved-line coordinate row, `18` immediately before the row close or trailing entity reference is a standalone zero. At the byte-bounded end of a positional scalar-slot array, terminal `18` is a standalone zero.

An expanded `Model_L05P` or `Model_L05_PX` heap owns a count-bounded
`double_xar` array of logical slots. Its physical token sequence starts with
literal one `10`, an optional one-byte `e5` repeat, one model-scale slot, and
literal zero `0b`. The metric model-scale image is `07 23 11 2e`. The imperial
model-scale image is `28 <tail7> 23 11 2e`. Each complete scale image supplies
one logical slot. The following fixed control `e8 26 d6 95` supplies no slot.
An optional `10` after the control supplies one further logical slot.

Exactly six logical bounding fields follow this model prefix. Eight-byte
openers `2d`, `41`, and `46` bound one field. Seven-byte openers `31`, `4a`,
`54`, `6d`, `73`, `8a`, `8b`, `8c`, `92`, `93`, `9a`, `9b`, `9c`, `9f`, `a3`,
`a5`, `a8`, `bb`, `bf`, `d2`, and `df` bound one field. An unlisted opener
leaves the table unresolved; seven bytes is not a default.
The `46` and `2d` fields reconstruct `40 <tail7>` and `c0 <tail7>`. Other
bounded field images retain their numeric value as unresolved.

In the model prefix or bounding lane, `e5` consumes exactly one source byte
and emits two copies of the immediately preceding logical value. It has no
suffix. A bounding repeat requires a preceding bounding field. The repeat
preserves an unresolved preceding value as unresolved. The model-scale slot
following a prefix repeat has its own complete source extent.

An expanded `UnitSystemDef_L03` heap owns a separate ten-scalar `double_xar`
grammar. The five ordered scale-offset pairs describe length, time, mass,
temperature, and angle. Its one-byte forms are `07` for `0.001`, `0f` for one,
and `18` for zero. Its three-byte `2f XX YY` form reconstructs
`40 XX YY 00 00 00 00 00`. Its eight-byte `28 <tail7>` and `2d <tail7>` forms
reconstruct positive `3f <tail7>` and `40 <tail7>`. Its seven-byte
`68 <tail6>` and `6c <tail6>` forms reconstruct `3f dd <tail6>` and
`3f e1 <tail6>`. A generic scalar lane does not select these values.

The owning `type_har` contains one `H` per logical `double_xar` slot. Its
character-heap runs `e4`, `e5`, and `e6`, each following an explicit `C`, emit
one, two, and three `C` characters. The run-expanded character count must equal
its declared count. A complete scalar heap reaches exactly its declared
logical count and stops before the next named-record header
`e0 03 string_xar\0`; that header supplies no terminal slot. Physical token
bytes remain in source order. Each token records its expanded-section offset,
logical start index, and logical width, including width two for `e5` and width
zero for the model control. Their concatenation is exactly the scalar body.


The following token may itself begin with `18`. In a positional surface row,
the surface-only `73`, `a0`, and `bb` openers also terminate the preceding
standalone `18` zero.

The seven-byte scalar `5e b2 b3 b4 b5 b6 b7` reconstructs IEEE-754 bytes `3f d3 b2 b3 b4 b5 b6 b7`.

## 3. Surface namespace: `srf_array`

`srf_array` provides surface and face-reference identifiers.

`VisibGeom` is the material model-geometry namespace when it contains
`srf_array` or `crv_array`. `NovisGeom` is a separate invisible and construction
namespace and its identifiers do not join the visible namespace. A physical
`DEPDB_DATA` section does not supply a fallback visible namespace or its census
when `VisibGeom` is absent or sparse. Geometry-looking labels in that physical
section do not establish row ownership.
An identified DEPDB layout does not grant a physical section this namespace.

| Item                  | Rule                                                                                |
| --------------------- | ----------------------------------------------------------------------------------- |
| Count header          | `srf_array\0 f8 <count>`                                                            |
| ND count              | Count from the selected geometry payload.                                           |
| DEPDB count           | Sum `srf_array` counts across concatenated geometry subsections.                    |
| Positional row header | `<geom_id_ci> <geom_type> <feat_id_ci> <orient> <boundary_type> <next_geom_ptr_ci>` |
| Orientation bytes     | `01`, `f6`                                                                          |
| Boundary bytes        | `00`, `01`, `06`, `08`, `f6`                                                         |

The `geom_id`, `feat_id`, and `next_geom_ptr` fields of positional and
named-record rows also use the packed tier
`c0..df XX YY = ((head-c0)<<16) | (XX<<8) | YY`, which stores values of at
least `0x4000`. The `topol_ref_data` owner `list_id` also accepts the packed
tier for values at least `0x4000`.

A counted surface-array frame ends at the next `srf_array`, `crv_array`,
`lo_array`, or `qlt_array` label. Header-shaped bytes outside that frame do not
belong to it. A byte range owned by a bounded named prototype parameter cannot
start a sibling surface row. The header of a row that starts at the frame start or
after `e3` owns its bytes, and no other row starts in them. The count is the frame's slot extent; a slot may
have no materialized fixed-prefix row header. Every unique validated row inside
the frame is retained when the validated-row count does not exceed the stored
count. In a frame with more validated headers than slots, the named-record row
and the headers that start at the frame start or after `e3` are the rows when
four conditions hold: they are as many as the slots and have different
identifiers; the section has one `crv_array` and all the edges that it counts
are read (§4); an edge names each of them as `F0` or `F1`; and no edge names the
identifier of another header of the frame. The other headers
are then bytes of row bodies, and the frame is charged one
`creo/geometry.surface-row-start-reading` diagnostic with their number. An edge
can also name a surface that has no row, so a name without the count selects no
row. In all other cases more validated headers than slots makes the frame
invalid, withholds all rows from it, and charges one
`creo/container.surface-array-overfull` loss with the number of the headers. A
frame is complete only when its number of unique validated rows equals the
stored count.
Datum and prototype joins require a complete
frame and do not use rows from an incomplete frame.

A positional surface parameter body ends at its compound close, the next validated surface-row header, or a named-record header. A named-record boundary has `e0`, a field-type byte in `00..24`, a nonempty ASCII identifier beginning with a letter, and a null terminator. An `e0` byte inside an opaque numeric or pointer token is not a boundary.

Row bodies end at a valid row-close marker, named-record header, or a following positional row header that matches the row schema. Scalar-token length takes precedence over structural-byte interpretation, so an `e3` byte inside a complete scalar does not close the row. The first row after `srf_array\0` can be a named-record row with the fields `geom_id`, `geom_type`, `feat_id`, `orient`, `boundary_type`, `next_geom_ptr`, `envlp`, `outline`, and `local_sys`.
Named-record rows require one defined `orient` byte and one defined `boundary_type` byte from the row header value sets. An absent or undefined discriminator does not define a surface row.
`geom_id` is unique within one selected namespace.
CADIR decision: where rows read from different streams of one namespace carry
one `geom_id`, the native surface-row arena states the first row in the order
the streams are read (CADIR §2.2). Each later row is read and not stated, and
is charged one `creo/container.surface-row-repeated` loss that names the row
id and gives the row's stream and offset. The repeated id still types
no positional surface from either row.
In one stream, bytes inside a row body can also read as a row header with the
`geom_id` of a row. A row starts at the start of its frame or after an `e3`, so
the one reading that starts there is the row. Where two or more readings with
one `geom_id` start there, none of them defines a row, and the frame is charged
one `creo/container.surface-row-repeated` loss.
A nonzero `next_geom_ptr` may reference a rowless face use, so materialization of
its target is not a row-acceptance condition.
Plane envelope and post-envelope local-system bodies use the same grammar for
each defined boundary byte; `boundary_type` does not select their scalar layout.
The family-aware positional parameter body owns complete scalar tokens. Its
compound close bounds the plane envelope when a header-shaped byte inside a
complete parameter scalar interrupts the structural envelope walk. The
following compound-close-bounded body is the local system.
A positional row may then carry a complete contour chain after the local-system
close. Its grammar is:

```
contour          := <curve_hdr_ptr_ci2> <trv> <envlp0> <envlp1> <envlp2> <envlp3> <close>
chain            := contour_terminal
                  | contour_intermediate ([<f7> <reference_ci>] contour_intermediate)*
                    [<f7> <reference_ci>] contour_terminal
curve_hdr_ptr_ci2 := canonical two-byte compact integer (`80..bf` lead)
trv              := `00` | `01` | `02` | `03` | `f6`
contour_intermediate := contour with `close = e3`
contour_terminal := contour with `close = e1`
```

Each `envlp` slot uses the positional surface-row scalar lane. The four slots
remain in source order. `34 <byte> <byte>` occupies one unresolved three-byte
slot and has no numeric value. An `e3` contour close may be followed by the
optional separator reference `f7 <reference_ci>` before the next contour. The
terminal `e1` closes the chain; row-tail data follows it. A chain requires its
terminal marker and all four envelope slots for every entry.
The contour role byte follows the complete two-byte curve-header reference.
Three-byte packed compact-integer headers (`c0..df` lead) are not yet decoded
as contour chains; the reader treats them as header leads and reports them as
unresolved rather than absent. An ordinary contourless row whose tail after
the local-system close consists solely of a nonzero canonical two-byte
identifier followed by `e1 e3` (or `e1 f4 <byte>` at the end of a frame) carries
no contour chain; a positional plane row whose `local_sys` closes with the
optional null contour pointer `e1` before `e3`, `e1 e3|e0`, or
`f7 <reference> e3` likewise carries no contour chain.
`trv = 01` identifies an outer boundary; `trv = f6` identifies an inner
boundary. The role is independent of chain order and surface-row orientation.
The role does not change the envelope coordinates. The values `00`, `02`, and
`03` do not establish an outer or inner role.

A contour binds to the unique closed successor loop on the same surface
reference and in the same topology namespace that contains its curve-header
reference. A complete classification requires a bijection between the stored
contours and those loops. A missing or ambiguous join does not classify a
loop. When the classification is complete, each `trv = 01` contour bounds a
separate face instance on that surface; the instances share the surface
carrier. Several outer contours on one carrier do not by themselves assign
each inner contour to a distinct bounded face instance.

The row tail ends with the `topol_ref_data` members `srf_flip_dat`, `list_id`,
and `list_type`. A named prototype states them by name. In a positional row of
a complete frame, the last bytes before the next row's `e3` opener, or before
the named-record header that ends the frame, are `e1 <list_id> <list_type>`:
a null `srf_flip_dat`, then `list_id` as a compact integer, a three-byte
`f5 <XX> <YY>` identifier, or null `f6`. `list_type` is the data type of the
row's owner and `list_id` is the owner's identifier. `list_type = 62` is the
`type` of a `body_array` entry, and `list_id` is its `body_id`.
`list_type = 39` is the `data_type` of a `qlt_array` entry, and `list_id` is
its `quilt_id`. A null `list_id` with `list_type = f6` names no owner; the
surface does not bound a body's material region. Any other tail leaves the
row's owner unresolved. When a surface row has no owner tail, a `qlt_array`
record with `data_type = 39` still names its quilt through `first_geom_ptr`,
unless its `used_by_feat_id` names a feature: that feature has used the quilt
up, and its body owns the rows.
Following `next_geom_ptr` over the unique `srf_array` rows from that root to
zero resolves the quilt's surface-row identifiers when the chain is complete;
every row in the chain is a quilt-owned face.
A `qlt_array` frame stores its count after an optional `f2` or `f3` marker
and `f8`. Its named first record stores `quilt_id`, `data_type = 39`, the
feature `feat_id`, `first_geom_ptr`, nullable `used_by_feat_id`, and
`next_quilt_ptr`. Later records store
`e3 <quilt_id> 39 <attr0> <attr1> <feat_id> <first_geom_ptr>
<used_by_feat_id> <next_quilt_ptr> <topol_ref_data>`.
Each attribute is a compact integer or a four-byte flag word beginning `ea`.
The topology member starts with null `e1` or compound `e3`.
An acyclic walk from `Geomlists.first_quilt_ptr` through unique quilt
identities to zero must contain the declared number of records.

The ND single-root layout stores `Geomlists.frst_geom_ptr` in place of
`n_bodies` and omits the surface-row owner fields. A positive root names its
one solid. With a nonzero `first_quilt_ptr`, a complete quilt-record walk, and
no stated row owner, the following owner assumptions apply. Every `srf_array`
label must open a counted frame whose count equals its rows, and each surface
identity must be unique:

- An unused quilt owns the visible rows reached through its `first_geom_ptr`
  and `next_geom_ptr` links. A link can pass through a unique `ActDatums` row
  with a further link; that row joins the list parts and is not a member.
  A datum row without a further link leaves the list incomplete. A used quilt with the solid's root leaves those
  rows with the solid. A repeated claim, a repeated datum link, or a quilt
  list that reaches the solid root prevents these assumptions.
- A boundary-`00` row outside the unused quilt lists belongs to the solid.
  This assumption also covers rows past an unread target of the solid chain.
- A boundary-`01` row belongs to its listed quilt. When a quilt surface list
  reaches an unread target, a remaining boundary-`01` row with that quilt's
  feature belongs to the quilt only if one such quilt names the feature.
- Boundary-`06`, `08`, and `f6` rows outside quilt lists have no material owner.
  A quilt claim on such a row prevents these assumptions.

An unresolved row keeps its owner unread. These assumptions apply only when
the solid root has one visible boundary-`00` row, every used quilt names that
root, and every unused quilt has a positive surface root. The stored
`n_bodies` and row owner fields, named or positional, take precedence. Each transferred face that
uses an assumed owner receives `topology.row-owners-inferred`; the note names
the source row and its byte offset. Each excluded quilt or unowned face
receives that note at topology transfer. Parsing alone charges no assumption.

A `geom_type = 22`, `boundary_type = 01`, `next_geom_ptr = 0` row is an
unbounded feature plane. When it is the unique plane row carrying its
`feat_id`, its placed carrier is the datum-plane definition for that feature.

A hybrid visibility section can expose a masked positional pcurve tail after
the clear prefix `e0 00 53 6c`. The remaining stored bytes use XOR `96` for
this tail production. The prefix also occurs in unmasked named PSB data; it
does not select XOR decoding or identify a complete geometry codec.
A tail row is admitted only by its complete framing and topology invariants:

```
e3 <curve_ci3> 00 <feature_ci3> <dir0> <dir1>
<eight packed scalar slots>
<face0_ci3> <face1_ci3> <successor0_ci3> <successor1_ci3>
00 00 e3 81 fa e1
```

The initial `e3` separates the row from the preceding terminator. `ci3` uses
canonical one- and two-byte compact integers and the packed identity form
`c0..df XX YY = ((head-c0)<<16) | (XX<<8) | YY`. This form does not extend
another scalar or identifier lane. Directions are `01 f6` or `f6 01`.
A complete row owns exactly eight scalar bodies and four topology identifiers.
Every materialized successor must contain the current side's face identifier.
The following named `lo_array` body remains separately bounded.

Packed scalar widths are one byte for `0a`, `18`, and `e4`; three bytes for
`1a`, `1b`, and `34`; eight bytes for `19`, `28`, `32`, `3c`, and `41`;
and seven bytes for `2c`, `40`, `45`, `4b..61`, and `a4..a7`. Their endpoint
slots are face-0 A, face-1 A, face-0 B, and face-1 B, with two coordinates per
endpoint. In this owned packed lane, `18` and `e4` are zero. The ordinary
lane's value for `e4` does not apply here. An undefined value retains the
complete scalar body and does not supply a numeric endpoint.

### 3.1 Surface families

| `geom_type` | Surface family                               |
| ----------- | -------------------------------------------- |
| `22`        | Plane                                        |
| `24`        | Cylinder                                     |
| `25`        | Cone                                         |
| `26`        | Torus or sphere representation               |
| `28`        | Spline surface                               |
| `29`        | Fillet surface                               |
| `2a`        | Linear-extrusion family, `ruled_srf` variant |
| `2c`        | Linear-extrusion family, `tab_cyl` variant   |

A decoder must not infer the kind of a row without a materialized parameter row from adjacent rows or topology.

### 3.2 Surface prototypes

`srf_prim_ptr` records contain the surface prototype fields. The prototype block closes with `f1 f7 <entity_ref> e3`. The close ends the prototype, not the surface row: the envelope, the row tail and the positional rows after it belong to the enclosing `srf_array`, also when `local_sys` is the last field of the prototype. The last `f9` field ends at the first close whose reference is nonzero, also when the field holds a scalar that has no reading. An `f9` scalar field body ends before that structural close, and a scalar field ending with bare `18` before it stores zero.
A twelve-slot named prototype `local_sys` (`f9 04 03`) or a six-slot named prototype `end_tangts` (`f9 02 03`) may also encode all of its slots using the §9.1 `frame_scalar` grouped lattice (`19..4a`, `4b..df`, `a4`, `0f`/`10`/`18`, and `e4..e6` repeat runs); for `local_sys` the upper 3×3 matrix must be strictly right-handed orthonormal. Decoding the exact declared slot count bounds the field past any `e3` mantissa byte, and for `local_sys` a structural `f1 f7 <nonzero_ref>` or `f2 f7 <nonzero_ref>` close terminated by `e3`, `e1`, or end-of-slice (or a bare trailing `e1`) ends the field.
In a named analytic surface-radius field, prefix `28` stores a positive
eight-byte scalar: `3f` is the implicit first IEEE-754 byte and the seven bytes
after the prefix are bytes one through seven. Prefix `2d` stores the positive
full-width form with implicit first IEEE-754 byte `40`. Prefix `04` stores the
largest double below one, `3fef ffff ffff ffff`. Prefix `0f` stores
`1.0`. A lattice prefix `19..4a` that no generic named-scalar form assigns
stores the frame-slot lattice scalar of §9.1, in the same forms the inline
radius suffix reads.
Within `5b` through `a3`, prefixes not assigned a generic named-scalar form
store a positive DICT scalar in seven bytes. The first two IEEE-754 bytes equal
the big-endian integer `3f75 + prefix`; the six bytes after the prefix are
bytes two through seven. Generic named-scalar forms retain precedence.
The `par_v_0` and `par_v_1` fillet parameter bounds use this positive DICT
lane and the generic named-scalar forms, but not the radius-only `28` form.
The family name inside `srf_prim_ptr(<family>)` is retained independently of
the normalized surface family; `tab_cyl` and `ruled_srf` remain distinct names.

| Prototype                                             | Named fields                                                    |
| ----------------------------------------------------- | --------------------------------------------------------------- |
| `srf_prim_ptr(plane)`                                 | `local_sys f9 04 03`, envelope, and domain fields               |
| `srf_prim_ptr(cylinder)`                              | `local_sys f9 04 03`, `radius`                                  |
| `srf_prim_ptr(cone)`                                  | `local_sys f9 04 03`, `half_angle`                              |
| `srf_prim_ptr(torus)`                                 | `local_sys f9 04 03`, `radius1`, `radius2`                      |
| `srf_prim_ptr(fillet_srf)`                            | Nested spline, tangent, flip, and `i_pnts` fields               |
| `srf_prim_ptr(tab_cyl)` and `srf_prim_ptr(ruled_srf)` | Local-system, curve/spline, parameter, and control-point fields |

In legacy ASCII persistence, a `geom_type = 0x28` (decimal 40) row has a model-space spline
carrier only when its direct `srf_prim_ptr(splsrf)` child has one complete type-2 array for
each of `i_points`, `u_params`, `v_params`, `u_tangts`, `v_tangts`, and `uv_deriv`.
`i_points` contains `U * V` model-space interpolation triples in u-major order. The
three derivative fields also contain `U * V` triples in that order. The carrier
construction selects the lower-u and upper-u rows of `u_tangts`, the lower-v and
upper-v columns of `v_tangts`, and the four `uv_deriv` corner entries in
`[lower-u/lower-v, lower-u/upper-v, upper-u/lower-v, upper-u/upper-v]` order.
The two parameter arrays are strictly increasing and finite, with at least two
values each. These fields define a non-rational, non-periodic clamped bicubic
NURBS surface with the source parameter ranges. A missing, duplicate,
non-array, dimensionally incomplete, or non-finite field does not define a
carrier. This carrier join does not by itself prove a trim curve, face
instance, or neutral B-rep. The interpolation arrays do not join the surface
to a trim or intersection curve; the spline surface therefore supplies no
pcurve endpoint witness or face-loop admission witness until that join is
present.

In legacy ASCII persistence, four additional surface primitives also define
model-space NURBS carriers when their fields are complete and finite:

- A `geom_type = 0x29` row with direct `srf_prim_ptr(fillet_srf)`, complete
  `envlp [2][2]`, `offset_type` in `{0, 1}`, `par_v_0 < par_v_1`, and
  `pnt_spline`, `ctr_spline`, and `tan_spline` children (`type = 12`,
  `tan_cond` in `{0, 3, 4}`, matching strictly increasing `params`, matching
  `i_pnts`, and `tangts` or `end_tangts`, with nonzero orthogonal radial
  vectors at every station) defines a rolling-ball NURBS surface through the
  same construction as binary `fillet_srf`.
- A `geom_type = 0x2a` or `0x2c` row with direct `srf_prim_ptr(tab_cyl)`,
  complete `envlp [2][2]` with `v_max > v_min`, a right-handed orthonormal
  `local_sys [4][3]`, and a `curve(spline)` child (`type = 12`, `flip` absent
  or in `{1, -1}`, strictly increasing `params`, and matching `i_pnts` and
  `tangts` of length at least two; `flip = -1` reverses the point and parameter
  order and negates the tangents) defines a degree-(3, 1) NURBS surface formed
  by extruding the piecewise cubic Hermite directrix (reparameterized onto `u`
  in `[0, 1]`) along the local-system axis over `[v_min, v_max]`.
- A `geom_type = 0x2a` or `0x2c` row with direct `srf_prim_ptr(ruled_srf)`,
  complete `envlp [2][2]`, a right-handed orthonormal `local_sys [4][3]`,
  `height = 0`, and `curve_1(spline)` and `curve_2(spline)` children
  (`type = 12`, `flip` absent or in `{1, -1}`, strictly increasing `params`,
  and matching `i_pnts` and `tangts` of length at least two) defines a
  degree-(3, 1) NURBS surface formed by linearly lofting
  `(1 - v) * C1(u) + v * C2(u)` in local coordinates over the merged normalized
  `u` knots in `[0, 1]` and `v` in `[min(v_min, 0), max(v_max, 1)]`.
- A `geom_type = 0x2b` (decimal 43) row with direct `srf_prim_ptr(srf_rev)`,
  complete `envlp [2][2]` with `u_max > u_min`, a right-handed orthonormal
  `local_sys [4][3]`, and a `curve(spline)` child (`type = 12`, `flip` absent
  or in `{1, -1}`, strictly increasing `params`, and matching `i_pnts` and
  `tangts` of length at least two) defines a rational degree-(2, 3) NURBS
  surface formed by revolving the piecewise cubic Hermite profile
  (reparameterized onto `v` in `[0, 1]`) about the local-system axis over the
  angular sweep `[u_min, u_max]` using rational-quadratic arc spans.

When an edge incident on an extrusion NURBS surface supplies pcurve endpoints
on its incident faces, an untrimmed surface boundary iso-curve is admitted as
the edge carrier and endpoint witness only when every mapped pcurve endpoint
pair agrees with the untrimmed boundary endpoints within stored-sample
tolerance; trimmed sub-intervals stay off the untrimmed boundary witness path.

Named `i_pnts` and `c_pnts` fields inside a nested curve record following a
torus prototype belong to that curve, not to the analytic torus prototype.

A nested `curve(b_spline)` record uses compact integers for `id`, `type`,
`tan_cond`, and `degree`. Its `params` array and `c_pnts` reference array are
independent fields. A `c_pnts` body `f8 <count> f7 <start_id> fb` denotes the
contiguous entity-reference range `start_id .. start_id + count`. `flip f1
<value_ci>` stores one compact integer. `offset_type <value_ci> f1 f7
<class-id>` stores one compact integer followed by a nonzero canonical class
reference. Both fields retain their complete wrapper bytes. `dum_array`,
`data_dbls`, and `data_type` are separate named fields. A `tan_spline` field
with no bytes before the next named-record header has an empty body. A
`frst_cntr_crv_hdr_ptr` field and its following `trv` field each store one
compact integer; the `trv` header terminates the preceding pointer body. A
`frst_cntr_ptr` field and a `next_cntr_ptr` field each store one compact
integer. The `envlp`, `outline`, and `srf_flip_dat` fields retain their bounded
body bytes exactly; their bodies end at the next named-record header or the
prototype close. These fields are part of the prototype's contour-chain data
and do not by themselves materialize a surface row or a face.
A named `envlp f9 02 02` body stores the parameter-space box
`[u0, v0, u1, v1]`, with `u0 <= u1` and `v0 <= v1`. Its four slots use the
member-frame slot lane of §9.1, including the `e4`, `e5`, and `e6` repeats of
the preceding slot. The lane adds `0d` (`0.25`) and the angular literals `11`
positive pi, `12` positive pi/2, `13` positive 2*pi, `14` positive 3*pi/2, `15`
negative pi, and `16` negative pi/2. The form `<n> <K> <b...>`, with `n` in
`00..02` and `K` one of these angular literals, is the angle with its last
`n + 1` IEEE-754 bytes replaced by the `n + 1` bytes `b...`. The complete
declared slot span owns compound-close (`e3`) bytes inside its scalar tokens;
those bytes do not terminate the field.
count-prefixed compact-integer array is typed as such only when exactly the
declared number of compact integers consumes the entire bounded field body;
trailing bytes make the field opaque.
Parent-feature array identifiers also accept `c0..df XX YY`, equal to
`((head-c0)<<16)|(XX<<8)|YY`.
`parent_feats` may append the exact trailer
`f7 <class-id> <entity-id> [e1 [f6 f6]]` after its declared compact-integer
array. Both trailer identifiers use the canonical entity-reference grammar and
are nonzero. The trailer does not add parent-feature identifiers.
Each array identifier names a feature that consumes the prototype surface. The
consuming feature depends on the adjacent surface row's `feat_id`.
In a counted `params` scalar array, `e5` supplies two consecutive zero slots
and `e6` supplies three. The expanded slots must exactly match the declared
count and the scalar tokens must consume the complete bounded field body.
`18` is either one standalone zero slot or a section-cache reference. The
declared count and field boundary must select exactly one complete tokenization;
zero or multiple complete tokenizations leave the field opaque.

Named prototype fields describe the first surface instance. Within a complete
counted `srf_array` frame, the immediately preceding row is the first instance
when it has the prototype's family. When the immediately preceding row has a
different family, or when the prototype occurs before the first row header, the
following same-family row is the first instance. The first instance retains
its named chart origin and signed basis through carrier reconstruction.
Positional row bodies carry the per-instance values for subsequent instances.

#### Complete spline interpolation rows

A complete `geom_type = 0x28` interpolation row stores ten envelope scalars:
`u0, v0, u1, v1, x0, y0, z0, x1, y1, z1`, then an optional `f7 <reference_ci>`.
The named first instance continues with `srf_prim_ptr(splsrf) e3`, named
`tan_cond f8 02 00 e4`, and six named arrays. A positional instance continues
with `e3 00 e4` and the same arrays without field names.

| Array | Element | Extent |
| --- | --- | --- |
| `i_points` | XYZ triple, u-major grid | `U * V` |
| `end_u_tangts` | XYZ derivative, lower-u boundary then upper-u boundary | `2 * V` |
| `end_v_tangts` | XYZ derivative, lower-v boundary then upper-v boundary | `2 * U` |
| `end_uv_deriv` | XYZ mixed derivative at four corners | `4` |
| `u_params` | Increasing parameter | `U >= 2` |
| `v_params` | Increasing parameter | `V >= 2` |

A named vector array starts with `f9 <extent_ci> 03`; a named parameter
array starts with `f8 <extent_ci>`. A positional vector array can state
`fc <extent_ci>`, and a positional parameter array can state `f8 <extent_ci>`.
Assumption: an omitted extent equals the corresponding extent of the preceding
complete spline row in the same counted `srf_array`. A refused spline row
ends this chain. A row that states all six extents can start a new chain.
Rows of other kinds between two spline rows do not affect the chain, whether or
not the decoder reads them.

The envelope and each array use separate scalar runs. They use the
`fillet_srf` spline scalar lane, with the quarter-turn literals `11..17` of
§2.3 and decimal literals `0b = 0.06`, `0c = 0.1`. These literals can also
supply the base of a low-byte replacement `00..02`. `e4`, `e5`, and `e6`
repeat the preceding scalar one, two, and three times. `e7 <n>` repeats it
`n` times for a one-byte count in `1..127`. A repeat has a preceding value
in its own run and fits that run's declared extent. Every scalar is finite.
A scalar run expands to at most 64 scalars per encoded byte.

The named row closes with `f1 f7 <reference_ci> e3`; the positional row closes
with `e3`. All arrays end before that close and before the next row or frame
boundary. The stored XYZ corners contain every interpolation point, with
relative tolerance `1e-9` and a unit scale floor of `1`.

The mixed-derivative array has the same u-major corner order as the point
grid: `(u0,v0), (u0,v1), (u1,v0), (u1,v1)`. The decoder charges
`creo/geometry.spline-row-extents-assumed` once per transferred surface that
uses omitted extents. Parsing a row does not charge the note.
This complete grammar owns its admitted and refused rows. The prototype
replay grammar below applies to other forms. Carrier reconstruction uses the
non-rational, non-periodic clamped bicubic interpolation constructor; it does
not establish trims, pcurves, or face admission.

A later positional `geom_type = 0x28` row replays its `splsrf` prototype
positionally. The row and prototype must be in one complete counted `srf_array`
frame, the frame must contain exactly one spline prototype, and the later row
must have the first instance's `feat_id`. In this replay form, the prototype
supplies the field order and all array extents; the row carries no field names, array headers, or
counts. Its body contains the leading envelope and outline, closed by `e3`,
then the two bare `tan_cond` compact integers, followed by `U * V` u-major
interpolation-point triples, `2 * V` u-boundary derivative triples, `2 * U`
v-boundary derivative triples, four mixed-derivative triples, `U` u-parameter
scalars, and `V` v-parameter scalars. The row's trailing frames use the
existing positional-row grammar. Every scalar is consumed in the spline
prototype's corresponding scalar lane; no byte is skipped between fields. The
replay body must end at its second structural `e3`, and the echoed tangent
conditions must equal the prototype values. A missing, duplicate, incomplete,
ambiguous, or byte-inexact replay remains native. A complete replay feeds the
same non-rational, non-periodic clamped bicubic interpolation constructor as
the first instance. It does not by itself bind a pcurve, trim, face, or neutral
B-rep component.

In the ND layout, a complete plane, cylinder, or torus prototype `local_sys` and family parameters define the first instance carrier. In the sequential support-triple production, slots 0 through 2 contain the first support direction. Slots 6 through 8 contain the second support direction. A torus prototype also admits slots 3 through 5 as a candidate second support direction. Exactly one admitted candidate has the same scale as the first direction and is orthogonal to it. Slots 9 through 11 contain the origin. The bounded scalar body encodes its declared slots sequentially; no byte may be skipped between slot encodings. Origin scalar literals outside the compact-image and rotation-matrix productions use their row-lane form when the prefix defines one. Other slot-9 prefixes use the signed first-coordinate lane defined for tabulated-cylinder directrix points; other slot-10 and slot-11 prefixes use the corresponding second-coordinate lane. The first-coordinate lane's `4a` form stores a negative coordinate in seven bytes: `c0` is the implicit first IEEE-754 byte, the six bytes after `4a` are bytes one through six, and the low byte is zero. The normalized cross product of the two orthogonal, equal-scale support directions is the analytic axis. A bare terminal `18` in the bounded `local_sys` body occupies one zero slot. Terminal `00 0c 98` in a positional plane support frame also occupies one zero origin slot. The same byte triple separates the two bound pairs in a cylinder outline; its meaning is fixed by the enclosing record grammar. A plane passes through the local-system origin, uses the analytic axis as its normal, and uses the first support direction as its parameter-space reference direction. A cylinder uses that axis and reference direction and requires one positive finite `radius`. A zero torus `radius1` and positive `radius2` define a sphere centered at the local-system origin. Positive `radius1` and `radius2` define a torus with respective major and minor radii centered at that origin. A complete tagged radius trailer on the first associated type-26 row overrides the prototype `radius1` and `radius2` for that instance; the prototype local system remains the placement source, and an overridden `radius1 = 0` selects a sphere.
For a generic positional plane support body, the slot-position coordinate lanes
are the primary interpretation. If that 12-slot parse does not satisfy the
finite equal-scale orthogonality invariant, the same bounded body is replayed
with the two tabulated-cylinder coordinate lanes enumerated at each scalar
prefix. The replay is accepted only when exactly one finite direct
parameter/normal frame consumes the complete body. A missing primary parse, a
compact or specialized prefix, or multiple valid replays does not select a
lane and leaves the local system unresolved.

A plane, cylinder, cone, or torus prototype can store a complete signed
axis-permutation matrix inside its bounded `local_sys f9 04 03` field.
This body uses the compact rotation production in §3.4. The following named
field bounds the frame. A cylinder or torus prototype also admits a complete general
orthonormal rotation matrix in the pcurve and cylinder-rotation scalar stream.
Its first nine slots are row-major direction values, its final three slots
are the origin, and the columns are the radial reference, transverse direction,
and signed axis. The complete field has twelve finite slots and an optional
terminal `e1` null marker. Its unique positive `radius` completes a cylinder
carrier; its unique nonnegative `radius1` and positive `radius2` complete a
torus or sphere carrier.

Within a sequential support-triple named prototype `local_sys`, `e7 <count>` advances over `count`
inherited scalar slots. The count is a positive compact integer, must not cross
the declared array extent, and does not assign values to those slots. Scalar
decoding resumes at the first slot after the inherited interval.

A prefixed orthogonal positional plane support frame begins with a zero-rank
triple followed by `a, 0, b, e4, 0, m` and three origin coordinates. The
support scalars satisfy
`a² + b² = 1` and `|m| = |a|`. The zero-rank triple occupies slots 3 through
5, `e4` copies `b`, and `m` supplies the magnitude of the negated first
component. The resulting support directions are `(a, 0, b)` and
`(b, 0, -a)`; the final three scalars occupy slots 9 through 11.
The compact rotation prefix `18 0f 18 e5 0f e4 18 e4` defines parameter
directions `(0, 0, 1)` and `(1, 0, 0)`, and normal `(0, 1, 0)`.
Its final three expanded slots are the origin coordinates.
The positional prefix `A 18 e6 B 18 C 18` uses signed unit tokens `0f` for
positive one and `10` for negative one. It defines parameter direction
`(A, 0, 0)`, zero middle triple, and normal `(0, B, 0)`, with `B = -A*C`.
The second in-plane direction is `(0, 0, C)`. Three origin scalars follow.
This is a direct-normal frame, not two in-plane support triples.

These positional X-axis images define two in-plane support directions and a
zero middle triple. Three origin scalars follow each image.

| Image | First support | Second support | Normal |
| --- | --- | --- | --- |
| `18 e4 0f e4 18 e5 0f 18` | `(0, 1, 0)` | `(0, 0, 1)` | `(1, 0, 0)` |
| `18 e4 10 e4 18 e5 0f 18` | `(0, -1, 0)` | `(0, 0, 1)` | `(-1, 0, 0)` |
| `18 e4 10 0f 18 e5 10 18` | `(0, 1, 0)` | `(0, 0, -1)` | `(-1, 0, 0)` |
| `18 e4 0f 10 18 e5 10 18` | `(0, -1, 0)` | `(0, 0, -1)` | `(1, 0, 0)` |
A trailing-rank orthogonal form stores `a, 0, b, e4, 0, m`, a zero-rank
triple, and three origin coordinates. It has the same `a² + b² = 1`,
`|m| = |a|`, copied-`b`, and negated-`a` semantics as the prefixed form.
A prefixed or trailing-rank body that is also a complete angular-stream plane
rotation (§3.4) is that rotation. Its rank triple is the rotation's signed unit
row `18 0f 18` or `18 10 18`, and `e4` repeats `b` in the row below
`a, 0, b`. The rotation's matrix columns define the plane chart.
A reflected-component form stores `(a, 0, b)`, a zero-rank triple,
`(b, 0, a)`, and three origin coordinates. The final stored `a` is reflected
across zero, so the second support direction is `(b, 0, -a)`.
A trailing-rank reflected form stores `(0, a, b)`, `(0, b, a)`, the rank
triple `(0, 0, 1)`, and three origin coordinates. The first two stored triples
satisfy `a² + b² = 1`; reflecting the final stored `a` gives support directions
`(0, a, b)` and `(0, b, -a)`.
In plane-support slot 8, prefix `50` stores a negative component in seven
bytes. IEEE-754 bytes zero and one are implicit `bf c2`; the six bytes after
the prefix are bytes two through seven.
In plane-support slot 6, prefix `4e` stores a positive component in seven
bytes. IEEE-754 bytes zero and one are implicit `3f cf`; the six bytes after
the prefix are bytes two through seven.

Two five-coordinate type-26 rows for one zero-`radius1` prototype encode the
two hemispheres of one Z-axis sphere. Each row stores
`x_min, z_start, y_min, radial_max, z_end`. The two radial minima are equal,
`radial_max - x_min` is the sphere diameter, and each axial span is one radius.
The axial spans share only the sphere-center endpoint and their union is one
diameter. The X and Y center coordinates are the midpoint of the radial range;
the shared axial endpoint is the Z center coordinate.
The prototype association for the frame and feature is unique. A frame and
feature with multiple torus-prototype associations does not pair its rows.

A complete plane envelope whose two model-space diagonal corners have exactly
one byte-equal coordinate defines an axis-aligned plane through that held
coordinate. The other two coordinate pairs are byte-distinct. This defines
the plane equation independently of the positional `local_sys`; it does not
define the plane's parameter-space reference direction.

A terminal-corner positional plane body ends `f7 1f` and has exactly one
scalar frame ending immediately before that trailer. The frame contains six
through ten scalars. Its final six scalars are two model-space XYZ diagonal
corners; preceding frame scalars and prefix bytes do not contribute to the
plane equation. Exactly one corner-coordinate pair is equal. That held
coordinate defines the axis-aligned plane equation.

The split terminal-corner form also ends `f7 1f`. It has one leading frame of
one or two auxiliary scalars and one terminal frame of exactly eight scalars.
One complete opaque prefix precedes the leading frame, one complete opaque
control span separates the frames, and no other bytes precede the trailer. The
terminal frame's first two scalars are auxiliary and its final six scalars are
the two XYZ corners. Exactly one corner-coordinate pair is equal and defines
the axis-aligned plane equation.

A complete positional cylinder body begins `11 18 13`, followed by axial
length and the first corner's three coordinates, then the second corner's first
two coordinates in the positional surface-row scalar lane. An opaque third
coordinate follows that prefix. The body then contains exactly one complete
twelve-slot positional `local_sys` and ends with one positive scalar radius.
The terminal radius has exactly one byte-valid positive scalar start that
consumes the body remainder; zero or multiple starts leave the body unresolved.
For an X- or Y-axis carrier, exactly one stored corner-coordinate difference
equals the positive axial length and the other stored difference equals twice
the radius. Slots 9 through 11 of the local system contain the model-space
origin. Its axial coordinate equals exactly one axial corner coordinate. The
axis points from that endpoint toward the other endpoint. Slots 0 through 2
contain the reference direction; reversing the axis also reverses that
direction. These fields define the cylinder carrier, radius, and bounded axial
length.

The compact axis-aligned positional cylinder body also begins `11 18 13` and
contains exactly seven surface-row scalars through the body boundary: positive
axial length followed by two XYZ corners. Exactly one corner-coordinate span
equals the axial length. Of the other two spans, exactly one is twice the
other. The smaller span is the radius and the larger is the diameter. The
second corner supplies the axial endpoint and the center coordinate on the
radius-span axis; the midpoint of the diameter span supplies the remaining
center coordinate. The axis points from the second axial endpoint toward the
first. The reference direction points from the diameter midpoint toward the
first corner.

The directrix-lane compact axis-aligned body has the same `11 18 13` opener
and exactly seven scalars through the body boundary, but every scalar uses the
first tabulated-cylinder directrix-coordinate lane. The first scalar is
positive. The remaining six scalars are two XYZ corners. Exactly one pair of
coordinate spans has a unique two-to-one relation; those spans are the
diameter and radius. The remaining coordinate is axial, and its corner span is
the bounded axial length. Origin, axis, and reference direction follow the
same second-corner, midpoint, and first-corner rules as the surface-row compact
body when the seventh scalar ends the body. A terminal `f7 17` or `f7 19`
reverses the corner orientation: the first corner supplies the axial endpoint,
and the axis and reference direction point toward the second corner. The
radius-span center coordinate remains the second corner in both forms.

A complete directrix-interval positional cylinder begins `18 e4 11`,
`18 e4 00 11 07`, or `00 11 07 18 13`. Seven scalars follow in the first
tabulated-cylinder directrix-coordinate lane: axial lower bound, first radial
bound, first transverse bound, signed axial length, second radial bound,
transverse center, and axial upper bound. The body then contains the exact
trailer `f7 17 e3`; later row operands can follow that close. The difference
of the axial bounds equals the signed length. Half the signed radial-bound
difference is nonzero, and the transverse center differs from the first
transverse bound by its absolute value. The radial midpoint, transverse
center, and axial lower bound define the origin. The sign of the axial length
defines the model-Z axis direction, the sign of the radial difference defines
the model-X reference direction, and the absolute half-difference is the
radius. The absolute signed length is the bounded axial length.

A quarter-turn positional cylinder stores two scalar bounds, the angular
upper-bound token `12`, and seven further scalars. The two leading values are
angular lower bound zero and axial lower bound. The seven values are axial
upper bound and two XYZ envelope corners. These values use the signed
first-coordinate lane with stateful `e4` through `e6` repeats and explicit
`18` zero slots. Compact literals `0e`, `0f`, and `10` encode positive one
half, positive one, and negative one. Repeat state continues across `12`;
a repeat must fit its bounded group. An optional `f7 <canonical-reference>` follows the corners,
then `e3` closes the envelope.

The next compound contains a complete compact rotation body as defined in
§3.4, one positive finite radius in the inline surface-suffix scalar lane,
and `e3`. Stored matrix rows zero and two are the radial parameter
directions `U` and `V`. Their cross product `U × V` is the directed
cylinder axis. The origin is the axis point. The axial corner interval equals the interval
obtained by mapping the two stored axial bounds through that frame. Each
transverse corner interval spans one radius and has the axis point at one
endpoint. Its other endpoint is the corresponding component of
`origin + radius * (U + V)`.
Exactly one complete frame-and-radius boundary defines this form.
The absolute axial-bound difference is the positive bounded length.
`SMT_THICKNESS` is the model parameter for sheet thickness.

For a first instance, the envelope ends at the following named prototype
header. The prototype supplies the complete signed frame and radius. Its
matrix column zero defines `U`, column two defines the directed axis, and
`axis × U` defines `V`. The same envelope equalities apply. A coaxial circular boundary has constant
axial parameter. Its endpoint angles lie in the stored angular interval;
the arc between those angles inside that interval is its bounded circle
interval. The interval runs from the edge's start vertex to its end vertex.
Adjacent cylinder domains that qualify the same edge agree on that
interval. Endpoint pairs on an adjacent plane constrain its circular
pcurve at those endpoints. The complete circle projected through that
plane's frame defines the pcurve between them.

A positive-lower-bound bend envelope stores two angular-stream scalars,
then `12`, then seven angular-stream scalars. The first pair is angular lower
bound `u0` and axial lower bound `v0`. The seven values are axial upper bound
`v1` and two XYZ envelope corners. The angular stream is defined in §4.1.1.
`0 < u0 < pi/2`, and `v0` differs from `v1`. Repeat state continues across
`12`, and each repeat fits its two-slot or seven-slot group. One optional
`f7 <canonical-reference>` follows the corners. The angular lower bound is an explicit literal; a leading `0f`, `10`, `12`,
`18`, or `e4` to `e7` control token opens the standard cylinder envelope
instead.

The following compound supplies the complete compact rotation and positive
radius through the quarter-turn compound grammar. A first-instance named
cylinder prototype supplies its complete frame and radius fields. The inline
and named basis mappings follow the quarter-turn production. Both radial
vectors and the axial vector are signed model-basis vectors. The parameter rectangle is `[u0, pi/2] × [min(v0, v1), max(v0, v1)]`.
Each stored XYZ coordinate interval agrees with the corresponding extremum
interval of its four mapped corners within `1e-9 * scale`. The scale is the
maximum of one, the radius, and the absolute origin and stored corner
coordinates. The positive axial length is `abs(v1 - v0)`.
This envelope also supplies the angular and axial bounds for a coaxial
circular boundary.

A signed axis-aligned positional cylinder begins `11`, one nonzero signed
axial length, and `13`, followed by one auxiliary scalar and two XYZ corners.
All seven fields after `13` use the positional surface-row scalar lane. The
auxiliary scalar has magnitude less than the axial length. Of the three corner
spans, exactly one equals the absolute axial length; of the remaining two,
exactly one is twice the other. The smaller radial span is the radius and the
larger is the diameter. Without a trailer, the second corner supplies the
axial endpoint and the axis points toward the first corner. A terminal
`f7 17` instead selects the first axial endpoint and points toward the second.
The diameter midpoint and the second corner's radius-span coordinate complete
the origin. The reference direction points along the diameter from its
midpoint toward the same corner as the axis.

A zero-support positional cylinder uses the same six-scalar envelope prefix as
the complete local-system form. Immediately before its three-scalar origin it
stores the support suffix `0f 18 e6 10 18 0f 18`; all nine support slots are
zero. A bare `18` may occupy the bounded final origin slot before the terminal
positive radius. Exactly one of the two stored corner-coordinate differences
equals the axial length, and the other equals twice the radius. The origin's
radial coordinate equals the midpoint of the radial corner pair, and its axial
coordinate equals exactly one axial corner. The axis points from that endpoint
toward the other. The reference direction points from the radial midpoint
toward the second radial corner.

A signed zero-support positional cylinder begins `11`, one nonzero signed
axial length, and `13`, followed by two three-coordinate corners in stored
`Z, X, Y` order. Immediately before its three-scalar model-space origin it
stores the support suffix `10 18 e6 0f 18 0f 18`; all nine support slots are
zero. A positive radius terminates the body. In XYZ order, one corner span
equals the absolute axial length, one equals twice the radius, and one equals
the radius. The origin lies at one axial endpoint, at the diameter-span
midpoint, and at one endpoint of the radius span. The axis points from the
origin endpoint toward the other endpoint. The sign of the stored length
selects the diameter-axis reference direction.

A signed radial-envelope positional cylinder begins `11`, one scalar, and
`13`, followed by seven surface-row scalars. The final six scalars store two
radial XY pairs, one axial sample, and one upper axial endpoint in the order
`x0, y0, z_sample, x1, y1, z1`. Exactly one radial span is twice the other;
the smaller span is the positive radius, the larger is the diameter, and the
second bound on the radius-span coordinate is the center coordinate. The axial
sample lies in the closed interval ending at `z1`. A body ending in `f7 19`
uses the negative scalar before `13` as its signed axial length and the first
scalar after `13` as an auxiliary bound. A body ending after the seventh scalar
uses the positive first scalar after `13` as its axial length and the scalar
before `13` as the auxiliary bound. The auxiliary bound has smaller magnitude
than the axial length. The negative form originates at `z1` and points toward
`z1 - abs(length)`; the positive form originates at that lower endpoint and
points toward `z1`. The diameter direction follows the axis sign.

A terminal-zero signed radial-envelope form stores a negative signed axial
length before `13`, an auxiliary scalar, five surface-row coordinates, and a
terminal bare `18` for `z1 = 0`. The auxiliary magnitude is smaller than the
length. The five preceding coordinates are `x0, y0, z_sample, x1, y1`; the
same radial-span and axial-sample invariants apply. The carrier originates at
`z1`, points in negative model Z, and uses the diameter direction selected by
that axis sense.

A precise center-to-edge positional cylinder begins with `18`, one opaque byte,
and one finite seven-byte body-local control scalar. A nonzero signed axial
extent and two XYZ samples follow in the surface-row scalar lane, then the
exact trailer `f7 19`. Exactly two sample-coordinate spans are equal and
nonzero; they are radial center-to-edge spans and their common magnitude is
the radius. The remaining span is axial and is greater than the radius. The
first sample supplies both radial center coordinates. Adding the signed extent
to the second sample's axial coordinate gives the precise origin coordinate;
the first sample's coarse axial coordinate lies between that origin and the
second sample. The axis points from the precise origin toward the second
sample. Of the two radial
model axes, the later XYZ coordinate is the parameter-space reference axis and
points from the first sample toward the second.

A precise held-center positional cylinder begins with `18`, two opaque bytes,
and one finite seven-byte body-local control scalar. It then stores a nonzero
signed axial extent, first model-X sample, one held radial center, literal `e4`,
second model-X sample, one radial edge, another literal `e4`, and the exact
trailer `f7 19`. Scalar fields use the surface-row lane; each `e4` is a unit
radius and the two radius values are equal. The held-center-to-edge distance
equals that radius. Subtracting the signed extent from the first X sample gives
the precise X origin. The second X sample lies between that origin and the
first sample and differs from the precise origin by at most one radius. The
cylinder's Y and Z origin coordinates both equal the held center. Its axis has
the sign of the signed extent on model X, and its reference direction is model
Z from the held center toward the radial edge.

A local-system-suffix positional cylinder ends with one complete twelve-slot
support frame and one positive scalar radius. Exactly one suffix before the
radius decodes as a cylinder local system whose first and second three-slot
support vectors are nonzero, equal-length, and orthogonal. Their normalized
cross product is the cylinder axis; the normalized first vector is the
parameter-space reference direction. Slots 9 through 11 are the model-space
origin and use the first tabulated-cylinder coordinate lane, including its
signed `46` form. The terminal scalar is the radius. This body defines an
unbounded carrier and no axial extent. Prefix bytes before the unique complete
suffix do not contribute carrier geometry.

A bounded rotation-matrix cylinder stores four parameter bounds in the order
`u0`, `v0`, `u1`, `v1`, followed by two XYZ envelope corners. Both parameter
intervals have increasing finite bounds. The ten scalars use the signed
first-coordinate lane and the compact rotation scalar forms in §4.1. They also
admit the surface-row tiny-magnitude literals of §2.3. Alternatively, the ten
envelope scalars, the `e3`-separated twelve-slot `local_sys`, and the trailing
radius may use the §9.1 `frame_scalar` lattice (with `0d` denoting `0.25` and
`e4..e6` repeat runs, requiring at least one grouped-lattice token `19..4a` in
the envelope). `18` is zero, and `e4`,
`e5`, and `e6` repeat the preceding scalar one, two, and three times.
Repetition carries across the four parameter bounds and across the six corner
coordinates; each group must be complete.

In the bounded cylinder-rotation stream, `19 <tail7>` reconstructs IEEE-754
bytes `3c <tail7>`, `32 <tail7>` reconstructs `bc <tail7>`, and
`41 <tail7>` reconstructs `bf <tail7>`. A bare `0d` literal is positive one
quarter. Each literal occupies one finite scalar slot and supplies the value
used by following repeats. A bounded named cylinder placement pairs either literal with its
complete ten-slot envelope. The inline rotation matrix and origin slots use the
same literals; positional envelope scalars keep the signed first-coordinate
lane, where `41 <tail7>` is positive. A named ten-slot envelope ends at its following
`e0 00 srf_prim_ptr(cylinder) 00` named-prototype marker.

An `e3` closes a positional envelope. Twelve finite scalar slots follow in
row-major order: a right-handed orthonormal rotation matrix and three origin
coordinates. The matrix columns are the radial reference, transverse
direction, and signed axis. The direction and origin slots share the compact
scalar stream; repetition carries across their boundary. The finite stored
components of the transverse direction can differ from exact orthogonality
by floating-point roundoff. One positive radius completes the body; it is followed by an optional
terminal `e1`, an optional `f7 <canonical-reference>` linkage field, and `e3`.
In this radius slot, `2d <tail7>` reconstructs IEEE-754 bytes `40 <tail7>`. The
inline surface-suffix scalar lane runs first, with `0e` for one half and the
other suffix scalar forms; the frame-slot scalar lane of §9.1 supplies only
literals that lane declines. A second radius slot may repeat the same value
before the terminal marker.

An active-datum first cylinder stores the envelope before its named cylinder
prototype. The unique prototype between that row header and the next row
header supplies the complete `local_sys f9 04 03` matrix and unique positive
`radius`. The row and prototype belong to one complete counted surface array.
Its named frame and a later positional frame use the same placement gate.

Within that complete counted array, a later positional rotation-matrix body
belongs to the unique preceding cylinder prototype with a complete named
rotation field and positive radius. Its envelope and matrix use the same
signed coordinate stream and corner constraints.

The axis has one coordinate within `1e-9` of `+1` or `-1` and two coordinates
within `1e-9` of zero; stored rotation components can differ from the exact
coordinate axis by floating-point roundoff.
Each radial corner coordinate lies between
the stored origin coordinate minus and plus the radius, and the stored radial
interval covers the computed patch-box extrema within scaled `1e-9` tolerance. The axial corner
pair equals the origin plus the signed axis times each axial parameter bound,
in either order. The origin, axis, reference direction, radius, and axial
span define the instance carrier. Complete scalar consumption and all corner
conditions are required together.

A named or inline cylinder whose rotation matrix uses `19` or `32` tokens is
read by two productions: the coordinate-axis production above and the
complete-rotation production, which admits a rotation whose columns are
exactly orthogonal and whose axis may tilt by a sub-unit amount, provided the
angular parameter interval and the corners agree with the carrier. The stored
extent interval lies inside the carrier coordinate extrema within scaled
`1e-4` tolerance; a coordinate parallel to the carrier axis has stored
endpoints equal to the carrier endpoints within scaled `1e-9` tolerance. A frame
either production admits is admitted, and the complete-rotation frame wins
when both do. A frame neither admits is refused, with one loss for the row. An inline body that the
complete-rotation production refuses is still given to the coordinate-axis
production. A quarter-turn or positive-lower-bound bend envelope followed by
such a matrix is read first by its own production; a frame that production
refuses is given to these two productions.

A cylinder row of the model surface arrays also has one complete-row
production. All slots use one scalar lane, whatever the section or the slot.
The row is:

| Field           | Slots | Content                                                                                      |
| --------------- | ----- | -------------------------------------------------------------------------------------------- |
| Limits          | 4     | `u0`, `v0`, `u1`, `v1`                                                                       |
| Outline         | 6     | two XYZ corners                                                                              |
| Envelope close  | -     | optional `f7 <reference>`, then `e3`                                                         |
| Rotation frame  | 9     | row-major matrix with the columns radial reference, transverse direction, and axis           |
| Origin          | 3     | the axis point at `v = 0`                                                                    |
| Radius          | 1     | positive                                                                                     |
| Row close       | -     | optional `e1` with an optional `f7 <reference>`, then `e3`                                   |

The lane has these tokens:

| Token                      | Slot value                                                                             |
| -------------------------- | -------------------------------------------------------------------------------------- |
| `04`                       | the largest double below one                                                           |
| `0b` `0d` `0e` `0f` `10`   | 0.06, 0.25, 0.5, 1, -1                                                                 |
| `11` `12` `13` `14`        | pi, pi/2, 2 pi, 3 pi/2                                                                 |
| `15` `16` `18`             | -pi, -pi/2, 0                                                                          |
| `00` `01` `02`             | the next byte selects a constant above (or `0c` = 0.1); one, two, or three bytes replace its low bytes |
| `19..4a`                   | the grouped lattice of §9.1, except the fourth form of each group                       |
| `4b..df`                   | the DICT form of §9.1; `a4 <tail6>` gives `bf c0 <tail6>`                              |
| `e4` `e5` `e6`, `e7 <n>`   | one, two, three, or `n` copies of the preceding slot                                   |
| `ea` `eb` `ec` `ed`        | the first three, four, seven, or eight IEEE-754 bytes; the other bytes are zero        |

A repeat stays inside the ten envelope slots or inside the twelve frame slots.
The matrix is right-handed and orthonormal. The axial limits increase. The
angular limits increase and span at most one turn. A row can store each angular
limit `1e-9` outside its nominal value.

The outline is the bounding box of the cylinder patch between the limits, for
any axis direction. Each of its six coordinates agrees with the patch within
scaled `1e-9`. When both corners are the same point, the outline states no
extent. For a half turn, the decoder assumes that the stored frame and radius
apply to the row. This assumption charges
`geometry.cylinder-point-outline-assumed`; a row with two distinct agreeing
corners does not charge it. Other one-point outlines have no complete-row
reading. A row that fails a condition has no complete-row reading. When
the complete-row reading and a production above state different cylinders, the
complete-row reading applies.

Two forms store the frame slots and the radius in the named fields `local_sys`
and `radius` of a `srf_prim_ptr(cylinder)` prototype. In the first form a
positional row stores the ten envelope slots, and the prototype follows them.
In the second form the first row of the surface array stores the limits in the
named field `envlp f9 02 02` and the outline in the named field
`outline f9 02 03`, and the prototype follows. Both forms use the same lane and
the same conditions.

A referenced inline-cylinder envelope begins with one complete `32` model
reference, followed by three first-directrix-coordinate scalars, six
first-directrix-coordinate scalars forming two model-space outline corners, and a
structural `e3`. The first and third directrix scalars are the axial parameter
bounds; the middle scalar is retained parameter data. The model reference does
not contribute geometry. The body after `e3` uses the ordinary inline
local-system and cylinder-radius suffix. A complete envelope without a unique
suffix interpretation remains native.

An inline cylinder may use the `11 10 13` placement-witness prefix before the
local-system suffix. The prefix stores one zero auxiliary slot, transverse
bounds `b0`, `b1` separated by literal `10`, the other transverse center
coordinate `c`, one complete `19` or `32` model-reference token, the signed-half
marker `0e`, and one `f7 <reference>` replay trailer. The omitted axial center
coordinate is zero. The prefix placement is
`origin = (midpoint(b0, b1), 0, c)`, `axis = +Z`,
`ref_direction = sign(b0 - b1) X`, `radius = abs(b0 - b1) / 2`, and no bounded
axial extent. The `e3` after the replay trailer starts the local-system suffix.
The suffix must provide one complete finite orthonormal frame and one positive
radius. Its candidate placement must agree with the prefix origin, +Z axis,
and radius; the prefix then resolves any compact-image sign ambiguity. A
missing or conflicting witness retains the row as native data.

A compound-local-system positional cylinder stores one complete twelve-slot
support frame and one positive radius between two compound closes. Row-local
control bytes can follow the second close. In its reflected XY support form,
the stored triples are `(a, b, 0)`, `(b, a, 0)`, and `(1, 0, 0)`, with
`a² + b² = 1`. The second stored `a` is reflected across zero, producing the
orthogonal support pair `(a, b, 0)` and `(b, -a, 0)`. The normalized cross
product is the cylinder axis, the normalized first vector is the reference
direction, slots 9 through 11 are the origin, and the following scalar is the
radius. This body defines an unbounded carrier.

A referenced planar-envelope positional cylinder begins `11 18 13` and stores
positive axial length, first radial bound, first axial bound, one complete
`19` or `32` model-reference token, second radial bound, second axial bound,
and positive radius. All geometric fields use the first tabulated-cylinder
directrix-coordinate lane. A bare `18` in either axial-bound slot is zero.
The radial span equals twice the radius and the axial span equals the stored
length. The cylinder origin has zero third
coordinate, the radial midpoint as its first coordinate, and the second axial
bound as its second coordinate. Without a trailer, the axis points from the
first axial bound toward the second and the reference direction points from the
first radial bound toward the second. A terminal `f7 17` or `f7 19` reverses
both directions while retaining the second-bound origin. The model-reference
token does not contribute a geometric coordinate.

A held-axis positional cylinder begins `11 18 13` and stores one held
coordinate, first radial bound, the literal separator `10`, first axial
coordinate, second radial bound, one complete `19` model-reference token,
second axial coordinate, and the exact trailer `f7 17`. Coordinates use the
first tabulated-cylinder directrix-coordinate lane. The two axial coordinates
are equal and the radial bounds are distinct. In model XYZ order, the radial
midpoint, held coordinate, and common axial coordinate define the origin. The
axis is positive Z, the reference direction points from the first radial bound
toward the second, and half the radial span is the radius. This body defines an
unbounded analytic carrier and does not define an axial extent. The
model-reference token does not contribute a geometric coordinate.
The complete held-axis body may be followed by `e3`, an inline local system,
one cylinder-radius suffix, and a second `e3`. In that form the held-axis body
is the placement witness. The suffix must define the same origin, axis line,
and radius. Exactly one suffix interpretation must agree; otherwise the row
remains native.

An axial/radial positional cylinder begins `11 18 13` and stores positive
axial length, first axial coordinate, one radial sample, second axial
coordinate, one complete `19` model-reference token, radial center, and the
exact trailer `f7 17`. All numeric fields use the first tabulated-cylinder
directrix-coordinate lane. A literal `10` separator occurs either immediately
before the radial sample or immediately after it. The axial-coordinate span
equals the stored length, and the radial sample differs from the radial center.
The separator before the radial sample selects the first axial endpoint as the
origin and directs the X axis toward the second endpoint. The separator after
the sample selects the second endpoint and directs the X axis toward the first.
The model Y origin coordinate is zero; the radial center is the model Z origin
coordinate. The radius is the absolute radial sample-to-center distance. The
reference direction is model Z with the sign opposite the radial offset. The
model-reference token does not contribute a geometric coordinate.

A signed-prefix axial/radial cylinder begins `11`, one nonzero signed axial
length, and `13`. It then stores one auxiliary scalar, first axial coordinate,
radial sample, literal `e4`, second axial coordinate, one complete `19`
model-reference token, radial center, and the exact trailer `f7 17`. Numeric
fields use the positional surface-row scalar lane. The auxiliary magnitude is
less than the axial length, and the axial-coordinate span equals the absolute
stored length. The second axial coordinate is the model X origin and the axis
points toward the first. Model Y is zero. The radial center is the model Z
origin; its distance from the radial sample is the radius, and the reference
direction has the opposite model Z sign. The model-reference token does not
contribute a geometric coordinate.

A repeated-diameter type-24 round body stores two scalar diameter endpoints
and two model-space XYZ extent endpoints. The body is either one contiguous
scalar frame after `15` or `00 15 1c`, or two scalar frames separated by the
literal byte `12`. In the compact-control form, one selector in `11..14`
precedes a one-scalar first-diameter frame, another selector in `11..14`
separates it from the seven-scalar second-diameter-and-extent frame. The
selectors do not contribute geometry. Three split-control forms use the same
one-scalar and seven-scalar frames: `14 <first> 00 13 1a <second-and-extents>`
and `00 11 13 <first> 14 <second-and-extents>`, plus `12 <first> 00 11 13
<second-and-extents>`. In the auxiliary-control form, selector
`19` or `32` precedes a two-scalar frame containing an auxiliary value and the
first diameter endpoint; literal `12` separates that frame from the
seven-scalar second-diameter-and-extent frame. The selector and auxiliary value
do not contribute geometry. The prefixed-control form begins with the five-byte
control field `eb ba <payload3>`, followed by the one-scalar first-diameter
frame, literal `12`, and the seven-scalar second-diameter-and-extent frame. The
control field does not contribute geometry. It exists only as part of this
complete layout. In any other body the next scalar can follow `eb ba`, `ec ba`
or `ed ba` directly. A replay body may append one
complete reference encoded as `f7 <reference-id>` after the last scalar frame;
that reference does not alter the envelope. The diameter endpoints are distinct. Exactly one
coordinate span between the extent endpoints equals their absolute difference.
That coordinate
is radial: its midpoint is the corresponding cylinder-origin
coordinate, its sign from the first endpoint to the second defines the
reference direction, and half its span is the radius. Removing that radial
component from the extent-endpoint displacement produces the nonzero cylinder
axis vector. Its magnitude is the bounded axial length, its normalized value
is the axis direction, and the first extent endpoint supplies the other two
origin coordinates.

A selector-corner interval cylinder begins with a selector in `11..14`, one
first-directrix-coordinate parameter, a second selector in `11..14`, one
first-directrix-coordinate parameter, and two XYZ corner triples in the same
scalar lane. The three-byte images `00 11 13` and `00 13 1a` carry selectors
`11` and `13` respectively. One complete `f7 <reference-id>` may follow the
corners. Exactly one corner-coordinate span equals the absolute parameter span.
That coordinate is the axis. Pairing the first corner with the first parameter
and the second corner with the second parameter under `corner - parameter`
gives a positive axis; pairing the same ends under `corner + parameter` gives a negative axis.
Exactly one pairing must produce one common axis-line coordinate. The two
transverse corner spans have one common positive magnitude, which is the
cylinder radius. The selector pair chooses the two transverse origin
coordinates from the corner extrema: `12,11` chooses `(max,max)`, `11,14`
chooses `(max,min)`, `14,13` chooses `(min,min)`, and `13,12` chooses
`(min,max)`. A seven-byte `92 <i48>` or `da <i48>` image in one transverse
corner slot is a placeholder. Its span equals the other transverse signed
span, which reconstructs the missing corner coordinate. More than one missing
transverse span is incomplete. Any other selector pair or non-unique axis,
pairing, or radius retains the body as native.

In a class-913 type-24 axial-interval corner body whose control shell does not
select a radial quadrant, the parameter and corner fields use the same layout,
but all four transverse corner extrema are candidate axis lines. Adjacent
support planes whose normals are perpendicular to the cylinder axis provide
tangency witnesses. Score each candidate by the number of support planes at
the stored radius from its line. Admit the unique candidate with a nonzero
maximum score. A tied or zero maximum retains the body as native. This body is
not a generated round-edge endpoint body.
The common positive transverse span is also the row's rolling-radius sample,
independent of which radial quadrant is selected.

A generated type-24 round-edge body has a control shell, two edge parameters,
two model-space endpoint triples, and an optional generated-entity reference.
This production applies only when the bounded row has no complete inline
non-plane envelope or local-system body. An inline body owns the carrier and
is not reinterpreted as a generated round-edge replay.
The control shell is one of `1b <control> 00`, `34 <control> 00`, a `32`
model-reference token with a seven-byte tail, `19 <scalar>`, `eb ba
<payload3>`, `ec ba <payload3>`, `ed ba <payload3>`, `5a b2`, or a bare `18`.
The control shell does not contribute geometry. The two edge parameters use
the first tabulated-cylinder directrix-coordinate lane. A positive DICT
parameter with prefix `p` in `4b..a3` takes its first two IEEE bytes from the
positive DICT lane of the seven-byte DICT form.
The signed directrix lattice handles all other parameter prefixes. The
separator after the first parameter is one byte in `11..14`, or three bytes
beginning with `00` or `34`; separator payload bytes are not scalar fields.
The second parameter follows the separator.

The six endpoint coordinates use the lane of the two edge parameters, with the
same positive DICT prefixes, in XYZ order. A complete endpoint sequence may end
at the body boundary or at `f7 <reference-id>`; a compound close may follow
that sequence when another bounded body is present. The reference identifies
the generated entity and does not supply a coordinate. The two triples are
samples on the generated round-edge carrier, not a carrier by themselves. A
class-913 replay supplies the constant rolling radius. The generated-entity
and topology join supplies the two incident support planes. Normalize their
normals and form every intersection of the two planes offset by `+radius` or
`-radius`. Keep a candidate only when the endpoints bind one-to-one to the two
unoffset support planes and both endpoint distances from the candidate line
equal the replay radius. Coincident candidate lines are one carrier; admit the
row only when one line remains. For perpendicular support planes this is the
mixed transverse-coordinate construction. The stored parameter interval is an
arc interval and does not become a cylinder length; a geometric axial span may
be retained when the endpoint projection is positive. Missing, conflicting, or
non-unique radius, ownership, support, or line evidence retains the row native.

The class-913 replay radius is carried by a bounded positional record. The
`f2 f7 80 a0` anchor opens the record, and the next `f3 f7 80 97 e2` anchor
closes it. Within that boundary, `01 f6` ends the preceding compact fields;
the first complete `0x29` short-form scalar after it is the replay-radius
candidate. A missing closing anchor or incomplete scalar yields no candidate.
The candidate is admissible only when it is positive and agrees with every
available observed rolling-radius sample and every placed generated-cylinder
radius for the owning feature. Conflicting or absent witnesses retain the
round body as native.

In a generated-entity-referenced round-edge endpoint body, the endpoint grammar
owns every coordinate through the generated-entity reference. In the
perpendicular form, exactly one pair of endpoint coordinate deltas has equal
nonzero absolute magnitude. That magnitude is the row's rolling-radius sample.
Its final coordinate is not a terminal radius suffix. In a class-913
generated-round context, axial-interval and endpoint body grammar takes
precedence over scalar-frame and terminal-suffix radius forms. Outside that
owning feature context, a byte-compatible body does not establish endpoint
ownership and remains eligible for the other complete type-24 grammars.

For perpendicular support planes, project the endpoint displacement onto each
support normal. The two absolute projections have the same positive magnitude;
that magnitude is the radius. Offset each support plane toward the cylinder by
the derived radius and intersect the offset planes. Both endpoints must lie at
the derived radius from the resulting line. This construction does not require
a separate replay radius. When a replay radius is present, both constructions
must define the same carrier.

The single-diameter type-24 form has one terminal frame of exactly eight
slots. Its first slot is auxiliary, its second slot is the positive diameter,
and its final six slots are two XYZ extent endpoints. Exactly one absolute
coordinate span equals the diameter. That coordinate is radial and follows
the same midpoint and reference-direction rules as the repeated-diameter
form. Removing it from the extent-endpoint displacement produces the nonzero
cylinder axis vector and bounded axial length.

In the terminal square-radial type-24 form, the final scalar frame has six
through nine slots and reaches the body end, one terminal control byte `00`,
`10`, or `18`, or one complete terminal entity reference. Its final six slots
are two opposite XYZ envelope corners;
preceding slots and frames are auxiliary. Exactly two absolute coordinate
spans are equal and nonzero. They are the radial diameters. A distinct nonzero
span defines the cylinder axis and finite axial length. The two radial
midpoints and the first axial coordinate define the origin. Half the common
radial span is the radius. When the distinct span is zero, the cylinder is
unbounded, its axis is the positive omitted model coordinate, and it has no
stored axial length. A finite body occupying a repeated-diameter frame and
control shell remains a repeated-diameter body and is not a square-radial form.

An exactly eight-slot terminal frame is a single-diameter form only when the
square-radial invariants do not also hold. If both the single-diameter and
square-radial forms satisfy their invariants, neither form defines the carrier.

Cylinder prototype local systems are parameter templates; their terminal
triples do not establish model-space origins. A named cone prototype with a
complete twelve-slot `local_sys f9 04 03` body and exactly one `half_angle`
defines the carrier of its uniquely associated first surface row: columns zero,
one, and two are the reference, transverse, and signed axis directions of a
right-handed orthonormal frame, slots nine through eleven are the apex, and the
finite `half_angle` with an absolute value in `(0, pi/2)` is the cone
half-angle. A named `half_angle` stores a DICT scalar or a lattice scalar
`19..4a` of §9.1: `28 <tail7>` gives `3f <tail7>`, and `41 <tail7>` gives
`bf <tail7>`. A lattice scalar whose value is no cone half-angle still ends its
field, and defines no cone. The points of a type-25 surface below give the
meaning of a negative half-angle.
Other cylinder and cone prototypes require a positional construction or feature
placement.

A cone `local_sys f9 04 03` contains twelve scalar slots: three direction
triples followed by three origin coordinates. The last scalar is `origin[2]`,
not a separate station parameter. The half-angle follows the local system.
The origin is the cone apex. Each resolved origin component uses the source
length unit. The three-byte image `2f 34 00` reconstructs binary64
`40 34 00 00 00 00 00 00`, or source-length 20.

A compact positional cone suffix stores its support directions followed by
three origin slots and one positive half-angle. In the zero/reference/short
production, the origin fields are one-byte `18`, an eight-byte `19` or `32`
image, and one complete three-byte scalar image. The reference image owns all
eight bytes. Its payload does not complete a wider preceding zero scalar or
supply another origin slot. The coordinate role does not establish the
unresolved image's numeric value, and it does not imply zero.

A separate envelope can precede the local-system operand. Each operand ends
with `e3`; a complete scalar payload owns any `e3` within its bytes. A complete
placed carrier requires every needed origin component or an independently
complete admitted construction. An unresolved origin image does not select
model zero or a point on a principal axis. Multiple distinct complete
constructions do not define one carrier.

The half-angle terminates the local-system operand, not necessarily the
surface row. A scalar immediately before `e3` is no half-angle without all
preceding operand fields. The axis sense is the stored third direction; the
sign of an apex coordinate does not select it.

A planar-envelope positional cone has an axis parallel to model Y and a
reference direction along positive model X. It stores positive outer and inner
apex distances, symmetric negative and positive radial bounds, and the paired
outer and inner Y stations. Subtracting each apex distance from its paired Y
station produces the same apex Y coordinate. The half-angle is
`atan(positive radial bound / outer apex distance)`. The body beginning `15`
separates the two apex distances with `18`, separates the inner station from
the positive radial bound with `18`, repeats the positive radial bound after
the outer station, and ends there. The body beginning `17` separates the apex
distances with `15`, repeats the negative radial bound after the inner station,
and ends with one complete model-reference token followed by `f7 2c`. The
model-reference token does not contribute a geometric coordinate.

A positional non-plane surface row with an inline carrier stores an axial
envelope, an outline, a twelve-slot local system, a family suffix, and the
contour chain in that order. The envelope is `<u> <v0> 12 <v1>` followed by
two model-space XYZ corners, an optional complete `f7 <reference-id>` replay
reference, and `e3`; the `12` is the separator between the two axial
parameters. The replay reference does not contribute geometry. The local
system has three direction triples followed
by one origin triple and is closed by `e3`. A cylinder suffix is one radius, a
cone suffix is one half-angle, and a type-26 suffix is `radius1 radius2`.
The suffix lane uses exact `18` for zero, `0f` for one, and `0e` for one half.
A type-26 radius slot also uses `0d` for one quarter, and its eight-byte
`2d <tail7>` form reconstructs `40 <tail7>`. These radius-slot
meanings do not apply to local-system coordinates or generic row scalars.
For type 26, a finite non-negative `radius1` and positive `radius2` define a
torus; exact `radius1 = 0` selects a sphere whose radius is `radius2`.

A complete orthonormal twelve-slot local system followed by exactly two
radius slots bounds the inline radius pair independently of placement.
Complete readings must agree on both radius values and their byte positions.
A complete unique pair can replay the uniquely associated prototype minor
radius only when its minor-radius bits equal the positive finite prototype
value. A tagged radius override takes precedence. Radius agreement alone does
not select a local-system origin, frame branch, or placed carrier. An already
resolved complete torus carrier also supplies the minor-radius replay when its
minor-radius bits equal the uniquely associated positive finite prototype
value; this uses the carrier's existing radius ownership and placement proof.

A selector envelope stores `<selector0> <v0> <selector1> <v1>` followed by the
same two XYZ outline corners, optional replay reference, and `e3`. A selector
is one byte in `11..14`, or `17`, `18`, or `20`, or the three-byte image
`00 11 13`. Selector bytes do not contribute geometry. The local system and
family suffix use the ordinary inline grammar. The two stored axial values
are the local-system axis parameters and the outline is the placement witness.
Every scalar in this envelope is the negation of its first
tabulated-cylinder directrix-coordinate value. A bare `18` in an axial or
outline-coordinate slot is exact zero and consumes one byte; the following
byte begins the next selector or coordinate slot. Two complete transverse
outline spans need not be equal because an oblique trim need not cover the
full radial diameter. The local-system center and family radius must contain
both spans under the carrier-placement witness.
`92 <i48>` and `da <i48>` each occupy one outline-coordinate slot. The integer
payload is not a coordinate. When exactly one transverse coordinate is absent,
defer it until the family radius and stored center are available. The known
bound must equal one radial extreme for exactly one sign of the stored center
magnitude; the missing bound is the opposite extreme. An absent axial
coordinate, two absent transverse coordinates, or a non-unique center sign
withholds the envelope.

An obliquely trimmed cylinder can instead store four consecutive envelope
bounds `u0 v0 u1 v1` without a separator. The `u` bounds use the positive
DICT or positional row lane, and the `v` bounds use the first
tabulated-cylinder directrix-coordinate lane; bare `18` in either `v` slot is
exact zero and consumes one byte. Six outline coordinates and `e3` follow.
The outline uses the positional row lane when its first slot is defined in
that lane. Otherwise, all six slots use the first directrix-coordinate lane
and each decoded value is negated to obtain its model-space coordinate. One
complete `f7 <reference-id>` replay reference may occur between the outline
coordinates and `e3`; it does not contribute geometry. Both intervals are
nondegenerate. A `12` byte inside a bounded scalar token is payload and does
not select the separated envelope production.

A local-system-suffix row may omit the axial envelope. Its body begins with
the local system and family suffix, or with an earlier row-local block closed
by `e3` followed by that local system and suffix. The suffix local system ends
at the next `e3`; its origin is already in model space and no axial extent is
defined. For a cone, a complete legacy planar-envelope block immediately
before the suffix is a witness for it: the family, dominant axis, and suffix
half-angle must agree across both operands. The witness supplies the
model-space placement when the suffix does not preserve a unique placement
interpretation. An incomplete or conflicting prefix does not supply a
carrier. A complete suffix is admitted only when its frame is finite and
orthonormal and its family suffix consumes the entire bounded body before the
terminal `e3`.

The local-system direction triples may use the explicit scalar lanes or one of
the compact axis images below. The images name the axis coordinate and expand
the nine direction slots. The envelope witness selects the model-space origin
and axis sense:

| Image | Axis coordinate |
| --- | --- |
| `A 18 e5 B 18 e5 C` | Z |
| `18 A 18 B 18 e6 C` | Z |
| `A 18 e6 B 18 C 18` | Y |
| `18 e4 A 18 0f 18 C 18 e4` | X |
| `18 A 18 e5 B C 18 e4` | Y |
| `18 0f 18 e5 0f e4 18 e4` | X |

Here `A`, `B`, and `C` are the image's single-byte signed unit tokens. The
image dictionary expands the support directions according to its slot lanes;
the stored origin and the envelope witness below select the model-space signs.
In `18 A 18 B 18 e6 C`, the first support is `B` on model Y and the stored
axis is `C` on model Z. In `A 18 e6 B 18 C 18`, the first support is `A` on
model X and the stored axis is `B` on model Y. The second support is the cross
product of the stored axis and first support.
In `18 A 18 e5 B C 18 e4`, `B` is the product of `A` and `C`. The first
support is `C` on model Z, the second support is `A` on model X, and the stored
axis is `B` on model Y.
In the inline non-plane grammar, `18 e4 A 18 0f 18 C 18 e4` has opposite
signed unit tokens `A` and `C`. It expands to first support `C` on model Z,
second support `+Y`, and stored axis `A` on model X. The same byte image in a
plane support grammar retains that grammar's plane-frame expansion.
An explicit frame consumes the first five direction coordinates, then
`18 e5 0f` fills the remaining direction matrix coordinates with
`[0, 0, 0, 1]`. The reflected form `18 e5 10` fills them with
`[0, 0, 0, -1]`. In both forms the final three slots are the model-space
origin. The standalone `18 e5` image expands to `[0, 1, 0]`. The remaining
explicit slots use the scalar lanes already defined for tabulated-cylinder
coordinates and positional surface rows. In a named `local_sys` body, lead byte
`0x52` decodes as the seven-byte positive dictionary token with IEEE high bytes
`0x3fc4`, and `18 e5 0f` at slot five fills slots five through eight with
`[0, 0, 0, 1]` before the standalone `18 e5` rule applies. An inline non-plane local-system
prefix also admits the complete compact rotation image of §3.4 when its first
nine direction slots consume the complete image with at least one repeat and
form a right-handed signed basis; its columns supply the reference direction,
transverse direction, and axis, and the compact origin production follows.

The three-coordinate origin operand after a compact image has the repeat
semantics of the compact plane origin in §3.4. `e4`, `e5`, and `e6` repeat the
preceding stored scalar one, two, and three times, and a repeat stays within
the three origin coordinates. The preceding value carries from the image's
final direction slot: it is `C` for the two model-Z images and zero for the
other images. Each literal replaces that value. Eight-byte `2d` and `46`
coordinates use the signed first-coordinate lane at every origin coordinate.
The three-byte `1b X Y` and `34 X Y` forms reconstruct IEEE-754 bytes
`3c X Y 00 00 00 00 00` and `bc X Y 00 00 00 00 00`.

The carrier placement is admitted only when the envelope, outline, and stored
frame provide one witness. The compact image names the axis coordinate, whose
outline span equals `abs(v1 - v0)` in the separated envelope production.
Other outline spans may have the same length. In the four-bound oblique
production, the outline interval on that coordinate is contained in the axial
parameter interval or overlaps it with one common endpoint. The latter form
stores an oblique trim whose other outline corner extends beyond the axial
parameter interval. In a referenced inline envelope, an oblique trim can
reduce that interval to one coordinate while the compact image still names the
axis; the placed axial parameter interval must contain that coordinate.
Solve
`{o + v0 C, o + v1 C} = {lo, hi}` for
`o in {+abs(s), -abs(s)}` and `C in {+1, -1}`, where `s` is the stored origin
component on that coordinate. One solution supplies the model-space axis
origin and direction. When symmetric bounds produce two solutions for the
same carrier line, the stored frame-axis sign selects one. If that sign does
not select a solution, the ordered `(v0, first corner)` and `(v1, second
corner)` correspondence selects one. For each perpendicular coordinate,
select the unique sign of its stored component for which the outline lies
inside `[center - R, center + R]`. Use the cylinder radius for `R`; for a cone use
`max(abs(v0), abs(v1)) * tan(half_angle)`; for a torus or sphere use
`radius1 + radius2`. A failed or non-unique witness retains the complete row
as native data and does not create an analytic carrier.
When one scalar image has several lane interpretations, apply these envelope
and outline tests to every interpretation. Discard interpretations that fail
the carrier witness. Admit the carrier only when the surviving interpretations
produce one equivalent carrier. A frame that is not orthonormal or whose radius
or half-angle is not in its domain is not an interpretation.
CADIR decision: the decoder tests a bounded number of interpretations of one
row. When it stops at that bound, a later interpretation could disagree, so the
row keeps its bytes as native data and charges
`creo/geometry.inline-frame-readings-capped`.

The local-system-suffix form has no envelope witness. Its stored origin,
normalized first direction, normalized frame axis, and family suffix define
the carrier directly. If more than one complete frame interpretation is
geometrically valid, the row remains native.

The resulting equations are: a cylinder has an axis through the resolved
origin, the witnessed direction, and the suffix radius; a cone has its apex at
the resolved origin, the witnessed direction, and radius
`abs(v) * tan(half_angle)` at axial parameter `v`; a torus has center at the
resolved origin, the witnessed axis, and the two suffix radii; and a sphere
has center at the resolved origin and radius `radius2`. The stored first
support direction, projected perpendicular to the witnessed axis, is the
parameter-space reference direction. The witness must agree with every
complete inline interpretation of the bounded body.

The direction triples and origin in a VisibGeom plane local-system row are
model-space values. A feature-definition section transform does not remap this
row: it places section-owned construction geometry and has a separate scope.
The direct and Z-reflected frame images remain candidate branches; a complete
pcurve whose mapped endpoints lie on the incident analytic carrier selects a
branch only when exactly one candidate satisfies both endpoints.

Family-26 and family-29 rows may omit the inline envelope and local-system
body. A contour chain and generated-entity binding establish ownership;
they do not supply missing carrier geometry. An analytic round carrier
requires its complete typed construction. A family-29 row that carries a body
uses the named
`fillet_srf` prototype roster (`srf_prim_ptr`, `pnt_spline`, `id`, `type`,
`gen_info`, `flip`, `tan_cond`, and `i_pnts`); its spline fields are not an
inline analytic carrier.

The next valid named field or the enclosing `e3` compound close terminates a named prototype field, whichever occurs first. A named-field header has a field type no greater than `24` and a nonempty identifier made from ASCII letters, digits, underscores, or parentheses. An `e0` byte inside a scalar token does not terminate the field. Bytes after the structural close belong to subsequent instance or namespace records.
A parenthesized `srf_prim_ptr(<family>)` record also ends at the next legacy
`srf_prim_ptr\0` record. Fields owned by that sibling prototype do not belong
to the parenthesized record. A following top-level `entity_ptr(<family>)`
record also ends the prototype; its named fields belong to that peer entity.

`radius`, `radius1`, `radius2`, and `half_angle` are scalar-typed fields. A body that does not complete a scalar token remains opaque and is not reinterpreted as a compact integer.
A scalar-typed named field body ends after its scalar token sequence, before a trailing structural close; an `e3` byte inside a scalar token payload is part of that scalar and does not end the field.
A named surface-prototype schema field occurs no more than once. Duplicate field
names make the prototype ambiguous; the bounded records remain retained, but no
field value is defined for that identifier.

In a geometry section containing exactly one `torus` prototype with a positive
finite `radius2`, a type-`26` positional row can replay that minor radius as
the final scalar of its terminal scalar frame. The scalar must end at the
row-body boundary,
must equal the prototype `radius2` exactly, and the row must not contain the
tagged radius-override form. This replay defines only the instance minor
radius. It does not define the major radius, center, axis, or parameter-space
reference direction.

Positional cylinder rows store cap-plane point data rather than a `local_sys` replay. Their per-instance radius does not inherit the prototype default; derive it from bound `fc 05` cap-circle geometry or from a byte-backed analytic construction.

Every complete positional-cylinder body is checked against each defined row
grammar. The carrier is admitted only when all matching grammars produce the
same origin, axis, reference direction, radius, and stored axial length. A
body with conflicting complete interpretations remains native.

For a class-911 row whose complete counterbore dimension tuple is established,
the positional radius must equal the bore radius or the counterbore radius.
Another radius remains native. An absent or ambiguous counterbore tuple does
not supply this gate.

A `tab_cyl` prototype can carry `i_pnts`, `end_tangts`, and `params` as
separate named fields. `params` uses `f8 <count>` and contains exactly `count`
curve parameters. Its `2d <tail7>` form reconstructs `40 <tail7>`. The `params`
header terminates the preceding `end_tangts` body even when the preceding
terminal `18` zero slot causes the generic token walk to span the header. A
terminal `18` in the bounded `end_tangts` body occupies one zero slot.
`end_tangts` uses the signed coordinate DICT lattice defined for the second
directrix-coordinate lane.
`i_pnts` and `i_points` are aliases for the interpolation-point scalar lane.
Within their bounded body, `f9 00` between coordinate tuples is a continuation
marker and occupies no coordinate slot. When that form leaves the final tuple
one coordinate short at the field boundary, the omitted terminal coordinate is
zero. A terminal `18` occupies one explicit zero slot.

A `tab_cyl` prototype with one `type` field equal to 19, one `degree` field
equal to 3, and one `c_pnts` field containing four consecutive control-point
identifiers has a cubic B-spline directrix. Its unique `params` field with
complete body `f8 08 18 e6 0f e6` stores the knot vector
`[0, 0, 0, 0, 1, 1, 1, 1]`. The knot count equals the control-point count plus
the degree plus one. Both endpoint knots have multiplicity four and the
parameter domain is `[0, 1]`. This owned knot production is separate from the
interpolation-point parameter production. It does not specify weights,
placement, trimming, or a surface chart.

The `tab_cyl` prototype's `local_sys f9 04 03` supplies a chart-origin vector.
In the complete form, all twelve slots are finite and slots 9 through 11 are
the vector. In the compact chart form, slots 0 through 6 are finite zero,
slots 7 through 9 are finite vector components, and slots 10 and 11 are
omitted or inherited; slots 7 through 9 are the vector. A replay joins its
prototype only when both records are in the same section and the prototype's
`c_pnts f8 04 f7 <start> fb` expands to the replay's four control-point IDs in
the same order. A missing or non-unique join leaves the prototype chart origin
undefined.

The `v` parameter of a `tab_cyl` surface from a cubic-curve replay or from a
prototype `dum_array` runs over `[0, |sweep|]` in document length units along the unit sweep direction, matching the stored pcurve `v`
coordinates on adjacent edges.

When a `tab_cyl` prototype carries `type = 19`, `degree = 3`, a contiguous
four-entry `c_pnts` range starting at `id0`, the cubic Bezier knot vector
`f8 08 18 e6 0f e6`, a right-handed orthonormal `local_sys` transform, and a
`dum_array` field, `dum_array` stores the four local-space directrix control
points in the exact form
`f8 03 <P0> f1 f7 <id0_ci> e2 <P1> e2 <P2> e2 <P3>`. Each point consists of
three consecutive member-frame scalars (§9.1), `id0_ci` matches the first
entry of `c_pnts`, and the record must consume the entire `dum_array` body.
Transforming the four control points through the row-major `local_sys` matrix
and origin yields the model-space cubic Bezier directrix; the third column of
`local_sys` is the unit sweep axis. The sweep length is the positive extent
along that axis from the owning row's six-scalar `00 0c 9a` frame, or from
incident ruling pcurves spanning `[0, length]` when the frame span is zero;
when both are present they must agree.

A complete `tab_cyl` row with a control-point directrix states its own frame
and directrix. Its positional body, after the surface-row header, is:

```text
<u0> <v0> <u1> <v1> <corner A: 3> <corner B: 3> [f7 <ref>] e3
<local_sys: 12> e3
<curve_id> 13 e2 [<color_ci>] 01 00 03 18 e6 0f e6
f8 04 f7 <id0> fb e2
f7 <ref> <P0: 3> f1 f7 <id0> e2 <P1: 3> e2 <P2: 3> e2 <P3: 3>
f2 f7 <ref> f6 e3
```

The ten envelope scalars use the surface-row scalar lane. `local_sys` and the
points use the member-frame scalars of §9.1, and `local_sys` also uses the
repeats `e4`, `e5`, and `e6`. The curve fields are `id`, `type = 19`, `gen_info`,
an optional `color`, `flip = 1`, `tan_cond = 0`, `degree = 3`, `params`,
`c_pnts`, `dum_array`, and the null `max_deg_fast_eval`.

The first instance of a structure names its fields, and the later instances
state the same fields in the same order without names. The surface structure
opens with `srf_prim_ptr(tab_cyl)` and the curve structure with
`curve(b_spline)`, each before its `e3`. The two structures take their names
independently. A named `local_sys` states `f9 04 03`, a named `flip` states
`f1` before its value, a named `params` states `f8 08`, and a named `dum_array`
states `f8 03` in place of the reference before `P0`. A named curve ends with
`max_deg_fast_eval f2 f6 f2 f7 <ref> e3`.

`local_sys` is a right-handed orthonormal row-major matrix and then an origin.
The surface is `O + M (C(u) + (0, 0, v))`, where `C` is the cubic Bezier curve
of the four points over `[0, 1]`. The row uses the part `u0..u1`, `v0..v1` of
this chart. Both intervals increase, and `v` can start at any value. `u0` and
`u1` can pass the ends of `[0, 1]` by `1e-6`. The pcurves of incident edges use
the same chart. Corners A and B are two opposite corners of the model-space
box of that part of the surface.

The reader computes this box from the ends and the interior turns of each
coordinate. Each side must agree with the stored corners within `1e-9` of the
largest of one and the two stored coordinates of that axis, in magnitude. A row
that fails this check or an interval rule transfers no surface and charges
`creo/geometry.tabulated-cylinder-row-unverified`. The transfer keeps the
carrier of a row that another `tab_cyl` production has placed.

The direction/directrix form of a `geom_type = 2c` positional body begins with
a three-scalar model-space sweep-direction frame followed by the bytes
`00 0c 9a`. The directrix construction begins after this marker. Replay-bound
rows carry a six-scalar frame after the marker; that frame does not contain two
straight-directrix endpoints. An optional terminal `f7` entity reference
follows the frame, and the following `e3` closes the positional body. Scalar
payload bytes inside the six declared slots do not close the body. In a row
without a cubic replay, the six-scalar frame stores
the start and end XYZ points of a straight directrix. A nonzero sweep direction
and nondegenerate straight directrix define an unbounded plane.
Frame slots using cache-indexed scalar forms resolve against the scalar cache of
the containing geometry section; the resolved values remain part of the
surface parameter record.

A `geom_type = 2a` positional body takes one of two forms after any leading
surface envelope and its `e3` close:

1. **Linear extrusion (`tab_cyl` / directrix frame):** A sweep-direction frame
   followed by `00 0c 9a` and the six-scalar directrix frame, closed by an
   optional `f7` entity reference and `e3`.
2. **Positional `ruled_srf` replay:** A twelve-slot `local_sys` transform
   followed by a finite scalar `height` (with optional `e3` separator) and two
   curve records (`curve_1` and `curve_2`), with optional `e3` separators after
   the first curve and at the record boundary. Each rail is an `arc_z` or a
   `line`, and at least one rail is an `arc_z`.

The first labelled `ruled_srf` row stores the same fields in the same order:
`srf_prim_ptr(ruled_srf)` followed by `e3`, `local_sys` with array prefix
`f9 04 03`, `height`, `curve_1(<family>)`, and `curve_2(<family>)`. Each curve
label names `line` or `arc_z` and precedes `e3`, optionally prefixed by `f1`.
The fields within each rail keep their names in the labelled row.

Each `line` record stores compact or referenced `id`, `gen_info`, signed
`flip`, and distinct finite `end1` and `end2` points. In a positional replay,
`gen_info` (`e2`) directly follows `id`. Positive `flip` starts at `end1`;
negative `flip` (`f6`) starts at `end2`. Both points use `local_sys`.

Each `arc_z` record stores compact or referenced `id`, compact `type = 15` (`0f`),
`gen_info` (`e2` with optional `f7` entity reference and subindex), signed `flip`
(`01` or `f6`, optionally prefixed by `f1`), `center` (3 scalars), positive
`radius` (1 scalar), `end1` (3 scalars), `end2` (3 scalars), strictly increasing
parameter bounds `t0` and `t1`, and unit normal `z_vec` (3 direction slots or
scalars), with optional `f8 03` vector prefixes. In local curve space, both
endpoints lie on the circle of the stored radius about `center`, perpendicular
to `z_vec`, and rotate from `end1` to `end2` around `+z_vec` by angle `t1 - t0`.
When `flip` is negative (`f6`), curve traversal starts at `end2` around
`-z_vec`. A bound can store `00 <constant> <byte>`, which replaces the last
IEEE byte of the named constant. Placing both rails into `local_sys` defines
the model-space ruled surface.

When a nonzero `t0`, opposite endpoints, and upper-bound token `11` contradict
the absolute upper bound, the reader assumes `t1 = t0 + pi` if that sweep
agrees with the endpoints. It reports
`creo/geometry.ruled-arc-end-bound-assumed` for each such rail. The loss names
the rail curve of a visible surface row, the surface of a non-visible row, and
the row record of a cross-section row. A bound read directly from its stored
scalar does not charge this assumption.

The native ruled chart uses `u` from zero to one along each rail in traversal
order and `v` from zero on `curve_1` to one on `curve_2`. On an arc, `u` is
the fraction of the angle from `t0` to `t1`; on a line it is the fraction of
the segment length. Equal `u` points on the rails join by straight rulings.
The neutral ruled carrier keeps each arc's stored interval. A line rail is a
degree-one curve over the interval of its arc rail. A native chart path maps
to the neutral chart through `u_neutral = t0 + u_native * (t1 - t0)`. Two arc
rails require equal stored intervals for this boundary mapping.

A constant-`u` chart path states a straight ruling. A constant-`v` path at
`v = 0` or `v = 1` states the corresponding rail. Its chart coordinates must
stay within `[0, 1]`, proceed without retracing, and place both solved edge
vertices in one unambiguous traversal order. Coordinates within `1e-9` of a
chart bound snap to that bound. An edge with a contradictory path and vertices
states no ruled boundary. An endpoint row and a sampled row for the same
curve and face must state the same oriented curve, interval, and chart ends.
These boundaries transfer as lines or circles with chart pcurves. They use
the common face admission and material-shell closure rules.

A repeated `tab_cyl` cubic-curve replay has this structure:

```text
<curve_id_ci> 13 e2 01 00 03
18 e6 0f e6
f8 04 f7 <control_point_0_ref> fb e2
f7 <successor_ref> <point_0_body>
18 f1 f7 <control_point_0_ref> e2 <point_1_body>
18 e2 <point_2_body>
18 e2 <point_3_body>
18 f2 f7 <terminal_ref> f6 e3
```

`13` is the curve type, `01` is the flip byte, `00` is the tangent condition,
and `03` is the cubic degree. The `f8 04` field names four contiguous control
point entities beginning at `control_point_0_ref`. The four packed point bodies
are bounded by the reference-bearing first separator, exactly two middle
separators, and the reference-bearing terminal trailer. The byte-exact replay
body begins at `curve_id_ci` and ends after the terminal `f6 e3`. A replay
belongs to the nearest preceding `geom_type = 2c` surface row after the
previous replay signature. Intervening rows from other surface families do not
consume it.
Ambiguous separators or a missing unique owner leave the bytes opaque.
The four point entities form the ordered cubic control polygon `P0, P1, P2, P3`. The first and last poles are the curve endpoints; the two interior poles are control points.
Each packed point body contains two directrix coordinates. A control point is
numeric only when two defined scalar tokens consume its entire bounded body;
partial scalar matches do not assign either coordinate.
In the first-coordinate lane, prefixes `4b..a3` outside the fixed forms of this
paragraph use the positive DICT mapping.
Negative prefixes `b3..cf`, `d0..dc`, `dd`, and `de..df` derive their two
leading IEEE bytes by adding the prefix to `BF2D`, `BF2E`, `BF2F`, and `BF32`,
respectively. Negative prefixes `a5..a6` and `a7..b2` add to `BF2B` and `BF2C`.
Prefixes `2c`, `4e..4f`, `52`, `54`, and `58..5a` reconstruct
`3F <tail6> 00`; `45` reconstructs `BF <tail6> 00`.
The fixed-width forms are `28 <tail7> → 3F <tail7>`,
`2d <tail7> → 40 <tail7>`, `31 <tail6> → 40 <tail6> 00`,
`41 <tail7> → 3F <tail7>` in the shared lane (negated to `BF <tail7>` during
tabulated-cylinder placement), `46 <tail7> → C0 <tail7>`, and
`4a <tail6> → C0 <tail6> 00`.
In the second-coordinate lane, prefixes `5c` and `5e..a3` use the positive DICT mapping.
Negative prefixes `a4..a6`, `a7..b2`, and `b3..c7` add to `BF2B`, `BF2C`, and
`BF2D`. Prefixes `c8..cf`, `d0..dc`, `dd`, and `de..df` add to `BF2D`,
`BF2E`, `BF2F`, and `BF32`, respectively. Prefixes `2c`, `4c..4d`, `50`, and `54` reconstruct
`3F <tail6> 00`; `45` reconstructs `BF <tail6> 00`; `28` and `41`
reconstruct `3F <tail7>`. During tabulated-cylinder placement, directrix point
bodies and envelope frames apply the symmetric sign-pair table (`41 → BF`,
`2d → 40`, and `46 → C0`), while shared surface-row scalar callers and the
paired-short partner lookup continue reading `41 <byte1> <tail6>` with high
byte `3F`.
A second-coordinate `4d <tail6>`, `50 <tail6>`, or `54 <tail6>` point token
omits IEEE byte one when the owning row's six-scalar frame contains exactly one
`41 <byte1> <tail6>` slot with the same six-byte tail. The token then
reconstructs `3F <byte1> <tail6>`, the value of that frame slot. Without such a
unique frame partner, the token uses the `3F <tail6> 00` form.

A replay-bound six-scalar frame stores two opposite corners of the directrix
and extrusion bounds. Slots zero and three use the first directrix-coordinate
lane (with `41 <tail7> → BF <tail7>` and `4a <tail6> → C0 <tail6> 00` applied
during tabulated-cylinder placement), slots two and five use the
second directrix-coordinate lane (with `41 <tail7> → BF <tail7>`,
`2d <tail7> → 40 <tail7>`, and `46 <tail7> → C0 <tail7>` applied during
placement), and slots one and four store the sweep bounds (with
`41 <tail7> → BF <tail7>` and `46 <tail7> → C0 <tail7>` applied during
placement, while `2d` already uses the first frame lane). When exactly two
frame-axis spans equal the first-to-last control-point spans of the two
directrix coordinates, those axes define the directrix chart. Interior control
points do not widen these spans. Each directrix axis is a single unit-slope
affine map `target = slope * local + intercept` (`slope` in `{+1, -1}`) matching
the stored frame pair in either order without flipping individual frame-endpoint
signs. A layout whose second and fifth scalar prefixes are `46` uses the
magnitude of the joined prototype chart-origin component on the first
directrix axis and zero on the second axis. The `_ 42 _ _ 18 _` layout uses zero
intercepts on both axes. Every other complete frame selects exactly one of a
zero-intercept chart, which retains the stored sweep-axis sign, and a
prototype-origin chart, which reflects the sweep-axis sign; the latter exists
only when a joined prototype supplies a nonzero first-axis component. The
prototype-origin intercept magnitude is finite and can have any model-unit
value; frame sign and reversal select its signed affine map.
The selected map and frame-axis assignment must be unique; otherwise the frame
is opaque. The remaining axis defines the extrusion vector. The four placed
points form a non-rational clamped cubic B-spline with knot vector
`[0,0,0,0,1,1,1,1]`.
For a replay-bound row, this unique ordered frame-axis construction defines the
extrusion vector independently of whether the bytes before `00 0c 9a` form a
three-scalar sweep-direction frame.

When a tabulated-extrusion NURBS surface is adjacent to a plane, one complete
surface control edge defines their intersection curve when the surface is
nonperiodic transverse to that edge, every control point on the edge lies in
the plane, and every other control point lies strictly on one side of the
plane. Exactly one of the four control edges must satisfy the rule. A
constant-U edge retains the surface's V degree, knots, control points, weights,
and periodicity; a constant-V edge retains the corresponding U data.

An adjacent plane that contains the extrusion vector intersects a clamped cubic
tabulated-extrusion surface along one generator when the four generator vectors
are equal, each generator's two rational weights are equal, and the weighted
cubic directrix has exactly one plane root in its parameter domain. Evaluating
the directrix at that root supplies the two generator control points. The
generator retains the surface's V degree, knots, rationality, and periodicity.

Two adjacent tabulated-extrusion NURBS surfaces share an intersection generator
when exactly one pair of their control edges encodes the same nonperiodic
degree-one NURBS curve. The control points are equal in forward or reverse
order, the knot vectors are equal after affine domain normalization in the same
orientation, and rational weights are equal up to one positive common scale. A
plane through that generator strictly separates every other control point of
the two surfaces, and neither surface is periodic transverse to the edge. The
shared curve retains one boundary's degree, knots, control points, weights, and
periodicity.

The fifth-slot `18` is a one-byte zero bound and does not consume bytes from the
sixth slot. Its first and fourth slots accept the complete first-coordinate
scalar lane; its third and sixth slots accept the second-coordinate scalar
lane. In the `_ 2d _ _ 2d _` layout, slots one and four also use the
first-coordinate lane. Scalar prefixes select the encoding of each coordinate;
they do not otherwise constrain chart selection. A missing or non-unique form
leaves the frame opaque.
Each endpoint bound carries its own stored sign; resolving a chart may negate
the two bounds independently. The resulting unit-slope affine map remains
unique.

A partial cone `half_angle` uses the positive DICT rule and is expressed in radians. Valid values lie in `(0, pi/2)`.

A positional `geom_type = 25` body can terminate with one positive-DICT
`half_angle` scalar immediately followed by the structural body-close byte.
The scalar has precedence over scalar candidates beginning inside its payload;
the following close byte is not part of the scalar. The bounded body transfers
the value and source offset as `cone_half_angle_override`.

The class-932 cap-envelope control prefix contains three seven-byte physical
scalar images, with literal `18` between the first and second images. The
layout table records their positions. These images have no established
numeric role or oriented-carrier interpretation. The following envelope and
optional radial suffix do not define a complete chart from their bounds alone.

In a class-932 companion cylinder body with the `11` opener, the complete
terminal axis-support/XYZ/radius suffix assigns the signed long form to
`41 <tail7>` in its first origin coordinate. Its IEEE high byte is `bf`;
other scalar fields keep their own lane rules.

An ND visible class-917 envelope-only cylinder or ring-torus replay stores
exactly ten angular stream scalars: `u0, v0, u1, v1`, followed by XYZ minima
and XYZ maxima. The first-instance prototype and replay belong to one complete
counted `srf_array`, have the same surface family and feature identifier, and
occur in that order. Exactly one prototype association qualifies. Its complete
first-instance carrier supplies the signed axis, reference direction, origin,
and radii. Both directions are signed model basis vectors. A ring torus has
major radius greater than the magnitude of its minor radius. The parameter
bounds are ordered. Angular bounds lie in `[-2*pi, 2*pi]` and span at most one
turn; the cylinder's second parameter is linear. The complete parameter
rectangle's six model-space extrema equal the stored XYZ extrema. Endpoints and
contained multiples of pi/2 supply those extrema for the signed-basis cylinder
and ring torus. The replay retains the complete first-instance carrier when
this equality holds.

An analytic circular-sweep boundary production has a class-917 owner, one
unique complete angular paired path with at least three samples, and a
constant-coordinate cylinder or torus chart. The constant coordinate agrees
through the complete sample sequence. This analytic chart defines the circle;
both carriers are planes, cylinders, or tori, and the circle satisfies their
complete analytic equations. A plane contains the circle center and has a
parallel normal. A cylinder is coaxial with the circle and has the same radius.
A torus contains a parallel ring whose radial and axial offsets satisfy the
tube-radius equation, or a meridian whose center lies on the major circle and
whose radius equals the tube radius. Every corresponding model-space sample
lies on that circle, and both chart images agree. Qualifying charts define the
same oriented circle. The ordered intermediate samples select exactly one
circle-axis direction and one arc from the edge's start vertex to its end
vertex, with a span of at most one turn. All intermediate angles increase
strictly inside that interval. A plane chart for this boundary is the circle's
exact projection into the plane frame, with the same parameter interval.

#### Complete cone, torus, and sphere rows

A complete positional `geom_type = 25` or `geom_type = 26` row stores the
following fields after `next_geom_ptr`:

1. Ten scalar slots: `u0, v0, u1, v1, x0, y0, z0, x1, y1, z1`.
2. An optional `f7 <reference_ci>`, then `e3`.
3. Twelve local-system scalar slots.
4. One signed half angle for type 25, or `radius1 radius2` for type 26.
5. `e3`, then the contour chain.

Each scalar uses the frame-slot lane of §9.1. This production also accepts
`05` as the negative of the greatest binary64 value below one; `0b`, `0c`,
`0d`, and `0e` as 0.06, 0.1, 0.25, and 0.5; and `11` through `17` as π,
π/2, 2π, 3π/2, -π, -π/2, and -2π. Low-byte replacements `00` through `02`
accept any nonzero one-byte constant of this production as their base.
`e4`, `e5`, and `e6` repeat the preceding scalar one, two, and three times.
A repeat stays within its run. The envelope, local system, and each suffix
scalar are separate runs. Every scalar is finite.

Local-system slots 0 through 8 form a row-major 3x3 matrix. Its columns are
reference direction `U`, transverse direction `V`, and axis `N`. They form a
right-handed orthonormal frame. Slots 9 through 11 give origin `O`: a cone
apex or a torus or sphere centre. For `R(u) = U cos(u) + V sin(u)`, the
surface points are:

- Type 25: `O + v (N + tan(half_angle) R(u))`.
- Type 26: `O + (radius1 + radius2 cos(v)) R(u) + radius2 sin(v) N`.

A half angle has absolute value in `(0, π/2)`. A negative half angle retains
the same `(u, v)` points when the neutral cone uses its absolute value and
reference direction `-U`. An axial interval below zero selects the opposite
nappe. `radius1` is nonnegative and `radius2` is positive. Zero `radius1`
selects a sphere; positive `radius1` selects a torus, including a spindle torus.

Both parameter intervals increase. The `u` interval spans at most one turn;
for type 26 the `v` interval also spans at most one turn. Each coordinate pair
of the stored corners gives its lower and upper extent in either order. The
parameter rectangle reproduces all six model-space extrema within `1e-9`
relative to the largest absolute stored coordinate or origin component, with
minimum scale one. Each frame column has squared length within `1e-9` of
one. Pairwise dot products have magnitude at most `1e-9`, and
`dot(cross(U, V), N)` is within `1e-9` of one.

A separate assumption admits one stored extent strictly inside the calculated
extent when the other five agree and none lies outside. For type 25 it admits
any number of such extents on coordinates that are not parallel to the axis.
The assumption is that this shortening preserves the stored carrier. It
charges `geometry.revolved-row-extent-assumed` only on this path. The
shortening rule remains open in GS-4066.

A named first instance stores the same frame in `local_sys f9 04 03` and its
suffix in `half_angle`, or `radius1` and `radius2`. A suffix field ends after
its scalar or after `f1 f7 <class_ci>`. Its unique positional envelope, when
present at the same row offset, obeys the same extent conditions. That
envelope ends after its tenth slot and its optional reference, where the
`e0 00 srf_prim_ptr(<family>)` header of the row's own family starts. The slot
count bounds it: an `e0` byte in a scalar payload is data, and a scalar form
that only the frame-slot lane defines does not move the end. A wholly
named row supplies the carrier through its frame and suffix fields. A complete
local-system value followed by `f1 f7 <class_ci> e3` ends before that trailer;
the next positional row starts outside the named value. This production takes
precedence over partial cone and type-26 productions.

### 3.3 Torus and sphere representation

A `srf_prim_ptr(torus)` prototype stores `e1[3], e2[3], e3[3], origin[3], radius1, radius2`. A sphere uses `radius1 = 0` and radius `radius2`; a torus uses nonzero `radius1`. Per-instance row-body overrides use a separate grammar.

In named `radius`, `radius1`, and `radius2` fields, compact tokens `0d` and
`0e` encode the positive values `0.25` and `0.5`, respectively. These tokens
belong to the positive radius lane; their generic signed-scalar meanings do not
apply.

The complete row uses the scalar lane in §3.2. Partial named prototype
`local_sys f9 04 03` coordinate slots use the signed
directrix-coordinate DICT lattice and fixed-width coordinate forms. Stock-vector
and zero macros retain their local-system expansion rules. Generic positional
row scalar mappings do not apply to these slots.

In slot 6, `41 b1 b2 b3 b4 b5 b6 b7` stores the negative fixed-width
coordinate whose IEEE-754 binary64 image is `bf b1 b2 b3 b4 b5 b6 b7`.
The `41` form in the other slots stores the positive image beginning with
`3f`.

Compact token `0e` encodes positive `0.5` in a named prototype local-system
coordinate slot. Its negative positional-row meaning does not apply.

In the named prototype local-system coordinate lane, `5d <tail6>` reconstructs
the negative IEEE-754 image `BF D2 <tail6>`.

In a named prototype local-system body, `18` immediately before a defined
coordinate-lane opener occupies one zero slot. The coordinate token begins the
next slot.

Within a `geom_type = 26` positional row, `2d b1 b2 b3 b4 b5 b6` immediately
before a structural control byte or the bounded body end is a seven-byte
negative coordinate token. Its value is the big-endian IEEE-754 binary64 image
`c0 b1 b2 b3 b4 b5 b6 00`. The trailing low byte is implicit; the structural
control byte is not part of the scalar. An unframed `2d` scalar retains the
generic eight-byte form. A type-26 radius slot reads `2d <tail7>` in its
eight-byte radius-slot form.

A `geom_type = 26` positional body trailer has the form `01 12 50
<selector_ci> <outline[2][3]>`. The selector is a compact integer. The outline
is six contiguous positional-row scalars and ends at the bounded body end. The
trailer transfers as `torus_outline_frame`; it does not assign radius or local
frame roles.

An untagged type-26 body can have the complete form `18 18 01 11 <scalar>
<coordinate[5]> 18`. The leading scalar is body-local and does not occupy a
coordinate slot. The five coordinates are contiguous positional-row scalars;
the terminal `18` closes the envelope and is not a sixth coordinate.

A type-26 body ending in `f7 1c` can store five terminal coordinates before
that close. The coordinates either occupy one contiguous five-scalar frame or
the final three scalars of one frame followed by a nonempty control payload and
a terminal two-scalar frame. Scalars preceding the final three-coordinate
suffix are body-local controls and do not occupy coordinate slots.

The untagged torus-envelope prefix begins after eight body-local bytes with
`18 94 3f 02 70 16 be fc 00 12 20`. Its direct form stores five contiguous
coordinates followed by `21`. Its split form stores two coordinates, `3a`, a
six-byte body-local control payload, and two more coordinates at the bounded
body end. The control payload does not occupy a coordinate slot.

A placement-complete positional type-26 row begins with an envelope ending in
`e3`, followed by a twelve-slot local system and two terminal radius slots.
Slots 0 through 8 are a row-major 3x3 rotation matrix. Columns zero, one, and
two are the reference direction, transverse direction, and signed axis of a
right-handed orthonormal frame; the axis equals the cross product of the first
two columns. Slots 9 through 11 are the model-space surface center. In the
twelve slots, `18` is zero, `0e` is positive one half, `0f` is positive one,
`10` is negative one, and `e4` through `e6` repeat the preceding scalar one,
two, or three additional times. `19 <tail7>` reconstructs `3c <tail7>`,
`32 <tail7>` reconstructs `bc <tail7>`, `41 <tail7>` reconstructs `bf <tail7>`,
and positive DICT prefixes `4b` through `59` use their positive DICT high
bytes. Surface-row tiny literals precede the first-coordinate lane before the
positional row lane. The two terminal radius slots use the type-26 radius-slot
lane (`0d` for `0.25`). Nonnegative `radius1` and positive `radius2` define a
torus when `radius1 > 0`, and a sphere of radius `radius2` when `radius1 = 0`.
The local system and both radius slots consume the remainder of the bounded
body, and this placement-complete reading takes precedence over an unverified
local-system-suffix reading. Named `srf_prim_ptr(torus)` prototypes accept the
same twelve-slot right-handed orthonormal local system. Positional type-25
cones (with negative half-angle) and positional type-24 cylinders (with
positive radius) whose envelope-closing `e3` is followed uniquely by this
twelve-slot right-handed orthonormal local system and terminal parameter
before `e3` establish their analytic carriers through the same column-major
frame. A local system in the
general orthonormal rotation-matrix production of §3.3 also completes this
row: its columns supply the reference direction and signed axis, its final
three slots supply the center, and the two terminal radius slots follow the
same grammar.

A bounded type-24 rotation carrier starts with ten stateful scalars:
`u0, v0, u1, v1, x0, y0, z0, x1, y1, z1`. The first four scalars are
its two angular and two axial limits. The last six scalars are its two
model-space extent corners. A terminal `f7 <reference_ci>` follows the ten
slots when the envelope carries a reference. A positive angular span is at
most one full turn, and the two axial limits differ.
An explicit parameter literal in an angular slot retains its angular value
when the complete inline rotation prefix is present.

The inline form continues with `e3`, one complete rotation frame, one positive
radius scalar, and `e3`. The named form places the same complete frame in
`local_sys` and its positive scalar in `radius` in the unique cylinder
prototype between this row and the next row of the complete counted surface
array. The named prototype starts at `e0 00 srf_prim_ptr(cylinder) 00`
after the complete envelope. A named `local_sys` field has the `f9 04 03` array prefix. Its exact
trailer is empty or `e1`. The radius field's exact trailer is empty, `e1`, or
`f1 f7 0e`. The signed control-only matrix form requires a direction repeat;
the floating matrix form uses the grammar in §3.4. A floating inline frame's
`19` or `32` direction token identifies its rotation production. A control-only
inline image establishes this bounded rotation production when its complete
frame, radius, parameter limits, and extent witnesses agree. Other
control-only inline images use their support-frame productions.

With frame columns `U`, `V`, and `N`, origin `O`, and radius `r`, the chart
is `O + r * (U * cos(u) + V * sin(u)) + N * v`. Each stored extent interval
lies inside the coordinate extrema of this chart over the stored limits within
scaled `1e-4` tolerance. A coordinate parallel to `N` has stored endpoints
equal to the computed endpoints within scaled `1e-9` tolerance.
The axial span supplies the carrier length. The source frame, radius,
parameter limits, and extent witnesses form one complete carrier.

A compact type-24 cylinder envelope has a model-space Y axis. Its direct form
is `14 <y0> <scalar> <y1> <x-center> <y0> <z0> <x-edge> <y1> <z1>`.
Its split form is `12 <y0> 14 <y1> <x-edge> <y0> <z0> <x-center> <y1>
<z1>`. The repeated axial bounds agree, `abs(x-edge - x-center)` equals half
`abs(z1 - z0)`, and both spans are nonzero. The cylinder origin is
`(x-center, y0, midpoint(z0, z1))`; its axis points from `y0` to `y1`, its
reference direction points from `x-center` to `x-edge`, its radius is half the
Z span, and its finite length is the Y span.

An `ActDatums` type-24 cylinder row with boundary type `00` or `01` can instead
carry a terminal seven-slot envelope frame. Its first slot is a nonzero signed axial
span, or the unique signed span is in an earlier scalar frame for a split
form. The remaining six slots are two opposite model-space corners. Exactly
one corner-coordinate span equals the absolute axial span. Of the other two
spans, one is exactly twice the other; the larger span is the diameter and the
smaller span is the radius. Zero, nonfinite, ambiguous, or otherwise
inconsistent spans do not define a carrier. The origin uses the diameter
midpoint, the axial coordinate of the second corner, and the held coordinate
of the first corner. The axis points from the second corner to the first. The
reference direction points from the first diameter coordinate to the second,
reversed for a negative signed span or a reversed row orientation. This
carrier remains in the `ActDatums` surface namespace; its numeric identifier
does not join a `VisibGeom` surface with the same number.

An XZ-axis type-24 cylinder body has the form `20 10 00 <z0-local> <aux>
<z1-local> <x0> <y0> <z0> <x1> <y1> <z1>`. The first-corner `z0` slot can use
the exact three-byte zero form `34 f0 00`; all other coordinates use the
positional row lane. The local and model Z deltas agree. The cylinder origin
is `(x0, midpoint(y0,y1), z0)`, its axis points along `(x1-x0, 0, z1-z0)`, its
reference direction points from `y0` to `y1`, its radius is half the nonzero Y
span, and its finite length is the XZ span. The auxiliary magnitude is less
than that length, and the body contains no trailing bytes.

A symmetric-revolution type-24 cylinder body begins with `15 <y0> 18 <y1>`
or `17 <y0> 15 <y1>`. Four geometric scalars follow: `<r0> <y1-opposite> <r1>
<y0-opposite>`. The `15` form has a zero byte before `r1`, repeats `r1`, and
then ends with `f7 19`. The `17` form repeats `r0` before `r1`, stores one
model-reference scalar after `y0-opposite`, and then ends with `f7 19`. The
repeated radial value agrees with its first occurrence. The two axial pairs
have one midpoint, the second pair extends beyond the first pair, and the
radial midpoint is zero. The cylinder origin is `(0, axial-midpoint, 0)`, its
axis points from `y0-opposite` to `y0`, its reference direction points from
`r1` to `r0`, its radius is half the radial span, and its finite length is the
first axial span. The model-reference scalar does not contribute geometry.

An axial-endpoint radial-sample type-24 cylinder body has two seven-byte
leading scalars separated by `18`, followed by `0e`, then `<x-radial> <y0>
<aux-radial> <radius> <y1> <z-radial> f7 19`. The leading scalars and auxiliary
radial coordinate are finite. The radius and Y span are nonzero, the auxiliary
radial magnitude does not exceed the radius, and `(x-radial,z-radial)` lies on
the stored circle. The cylinder origin is `(0,y0,0)`, its axis points from `y0`
to `y1`, its reference direction points opposite the X-radial sign, its radius
is the stored radius, and its finite length is the Y span.

A held-coordinate type-24 round envelope has three contiguous scalar frames
with slot counts two, two, and five. The first frame starts at the body with a
zero slot and ends before control bytes `78 ac`; the second starts immediately
after those bytes and ends before `24 00`; the five-coordinate frame occupies
the remainder of the bounded body. The replay form has frame slot counts two,
one, and six. Its second frame also begins after `78 ac`, two control bytes
separate it from the six-slot frame, the first slot of that frame is auxiliary,
and `f7 18` may follow the frame. The controls and auxiliary slot do not
contribute cylinder geometry. In both forms the five geometric coordinates are
`x0, y0, z, x1, y1`. The omitted second Z coordinate equals `z`. The cylinder
origin is `(x0, midpoint(y0, y1), z)`, its axis points from `x0` to `x1`, its
reference direction points from `y0` to `y1`, its radius is half the Y span,
and its finite length is the X span. Both spans are nonzero.

A bounded type-24 round envelope stores two diameter endpoints and two
three-coordinate extent endpoints. The diameter endpoints occur around a held
coordinate after `15` or `00 15 1c`, or across the single-byte `12` separator
between a two-scalar leading frame and a seven-scalar trailing frame. A split
zero-coordinate form has frame slot counts two, three, and three. Its leading
frame ends before `12`; the middle frame stores the second diameter endpoint
and the first two coordinates; the exact token `34 f0 00` supplies the third
coordinate as zero; and the terminal frame stores the second endpoint. At
least one corresponding extent-coordinate delta repeats the positive diameter.
Half that repeated diameter is the rolling radius; it is independent of the
generated cylinder carrier radius.

When all three extent-coordinate deltas equal the diameter, the envelope does
not select a cylinder axis. Two circular `MdlRefInfo` entities owned by the
same feature select an axis when their normals are parallel to that candidate
axis, they occupy its opposite extent-coordinate values, and each joins the
same pair of opposite radial-envelope corners projected onto its plane. The
circular pair may use either radial diagonal. The cylinder origin is the
radial midpoint on the first cap, the axis points toward the second cap, the
radius is half the diameter, and the cap separation is the finite length.
Exactly one candidate axis must satisfy both cap records.

The first-coordinate bounded round form is 50 bytes. It begins with `4c b7`,
stores the first diameter endpoint at offset 7, `12` at offset 15, the second
diameter endpoint at offset 16, and five contiguous first-coordinate-lane
extent scalars at offset 24. Terminal `18` at offset 49 is the zero-valued
sixth extent coordinate. The two diameter endpoints and five extent scalars
use the tabulated-cylinder first-coordinate lane, including its positive
eight-byte `2d` form. The common bounded-round diameter and unique radial-span
invariants apply to the resulting two three-coordinate extent endpoints.

The segmented first-coordinate bounded round form is 56 bytes. Byte zero is
`18`; the first diameter endpoint occupies bytes 1 through 8; bytes 9 through
15 are `70 bf e3 4f 05 11 10`; the second diameter endpoint occupies bytes 16
through 23; and six contiguous extent coordinates occupy bytes 24 through 53.
The body ends with `f7 19`. Both diameter endpoints and all six extent
coordinates use the tabulated-cylinder first-coordinate lane. The common
bounded-round diameter and unique radial-span invariants apply.

A type-24 surface row generated by a round feature may terminate with its
positive rolling radius in a seven-byte positive-DICT scalar. The scalar ends
the row body directly or is followed only by `f7 17`. Every type-24 row
generated by the feature must carry the same terminal radius before it defines
the feature's constant radius. A terminal eight-byte coordinate-lane scalar is
not a radius.

A type-24 row in a class-913 round feature that carries its own complete
positional cylinder frame, with bounded angular and axial parameters, defines
the cylinder carrier directly; the feature-level constant-radius replay is not
required for that row. A class-916 cut row is likewise admitted when its own
positional cylinder frame is complete and bounded; section geometry transfer
owns the other cut rows.

When a feature generates exactly one type-24 row and its entity tables select
exactly two reference circles with explicitly stored centers, equal radii,
parallel axes, and distinct coaxial centers, the circles place that cylinder.
The center displacement defines the cylinder axis line and length. The first
circle's stored axis, center, radius, and start radial define the oriented
cylinder axis, origin, radius, and parameter reference direction.

A tagged `geom_type = 26` radius trailer begins with `18 0d`, followed by one
positive radial scalar, zero or one selector byte, and `0e`. Zero or one
selector byte after `0e` precedes the terminal positive `radius1` scalar. The
`radius1` scalar ends at the bounded body end. The separator `00 0e 01`
identifies the relative form: the first scalar is the outer ring radius
`radius1 + radius2`, so `radius2` is its positive difference from `radius1`.
Every other defined separator stores `radius2` directly. `radius1 = 0` selects
a sphere; a positive `radius1` selects a torus.

Decoded positional parameter scalars retain their source offset and token length. Structural field binding uses these spans; scalar order alone does not assign frame or radius roles.
In the positional surface-row lane, `73 <tail6>` reconstructs
`3f e8 <tail6>` and `bb <tail6>` reconstructs `bf e8 <tail6>` as big-endian
IEEE-754 values. Each form consumes one prefix and all six payload bytes.
Bytes inside either token cannot open another scalar or terminate the row.
Each bounded positional body transfers to the Creo native
`surface_parameters` arena with its surface identifier, family, boundary kind,
exact body bytes, ordered decoded or opaque scalar slots, and maximal opaque
spans covering every byte outside those slots. A terminal scalar frame is the
last maximal contiguous scalar run whose final token ends at the bounded body
end. Its slot count assigns no endpoints, vectors, corners, or radius roles.
The complete owning production assigns those roles and selects its scalar
lanes; surface family or coordinate equality alone does not identify that
production. Defined type-26 contiguous and
control-split coordinate envelopes retain their ordered coordinates and
body-relative first coordinate offset in that arena. Scalar frames are the maximal
contiguous scalar-token sequences in byte order. The terminal scalar frame is
the final frame only when it ends at the body boundary.

Spline and fillet prototypes can carry `i_points`, `tangts`, `end_tangts`,
`end_u_tangts`, `end_v_tangts`, `end_uv_deriv`, `u_params`, `v_params`,
`ctr_spline`, `tan_spline`, `par_v_0`, `par_v_1`, and `offset_type` named
fields. Both extents in `f9 <dimensions_ci> <count_ci>` use compact integers.
The field declares exactly
`dimensions * count` scalar slots and retains unresolved slots in position.
`u_params` and `v_params` can instead use `f8 <count>` followed by exactly
`count` scalar slots; unresolved slots retain their declared positions. A trailing `f1 f7 <nonzero_ref>` prototype block close ends the field before its scalar slots are read. In `u_params` and `v_params`, `18` immediately before a positive DICT opener (`5b..a3`) encodes literal `0.0`, and `00 <constant_tag> <low_byte>` encodes that base constant (including `12` = π/2) with its final IEEE-754 byte replaced by `<low_byte>`.

In the spline point and derivative fields, `dimensions` is the number of
three-coordinate vectors and `count` is three. Vectors are serialized
consecutively. Each declared slot consumes one complete scalar token; an
unresolved seven-byte DICT token remains one opaque slot and its payload is not
searched for nested scalar openers. The complete declared scalar span owns
header-shaped and compound-close bytes inside its scalar tokens; those bytes do
not terminate the field. In `splsrf` prototypes and positional `splsrf`
prototype replays, `i_points`, `end_u_tangts`, `end_v_tangts`, `end_uv_deriv`,
`u_params`, and `v_params` use the member-frame slot lane of §9.1, `e4..e6`
repeats of the preceding slot, and `00 <constant_tag> <low_byte>` constant
overrides (including `0b` = `0.06` and `12` = π/2). In that lane, `2d` and `46` are positive and
negative eight-byte `>= 2` values, `31` is seven-byte positive `0x40`,
`4b..df` use the signed DICT high words (for example `b9` = `bf e6`), and
`0f`/`10`/`18` are `1.0`, `-1.0`, and `0.0`. In `fillet_srf`, `i_points` uses
eight-byte `28` and `41` positive sub-unit forms in addition to eight-byte
`2d`/`46` world coordinates, the positive DICT lattice, and the `b3`/`b9`
negative forms, and `end_v_tangts` uses the signed coordinate DICT lattice
defined for the second directrix coordinate lane. `u_params` and the seven-byte
`v_params` forms of `fillet_srf` use the positive DICT lattice, and `v_params`
also uses the eight-byte `28` positive sub-unit form.

A curved-edge fillet carrier has three splines. `pnt_spline` defines `P(v)`,
the `u = 0` boundary; `ctr_spline` defines `C(v)`, the locus of arc centers;
and `tan_spline` defines `T(v)`, the unit tangents along the fillet axis.
With `R(v) = P(v) - C(v)`, the carrier equation is
`S(u,v) = C(v) + R(v)*cos(u) + (T(v) cross R(v))*sin(u)`.
A straight-edge fillet uses a cylinder carrier. The emitted NURBS carrier uses
the native angle chart: the sweep interval is split into exact rational
quadratic arc spans on a native angle step, and the shared station parameters
are mapped by `(v - par_v_0)/(par_v_1 - par_v_0)` so the `v` domain is `[0, 1]`
and agrees with native fillet pcurve samples.

The direct `fillet_srf` form has the three spline fields and `par_v_0` and
`par_v_1`. In a positional type-41 (`0x29`) row, the 10-scalar envelope and its
closing `0xe3` precede an inline spline sequence in the order contact spline
(`pnt_spline`), centre spline (`ctr_spline`), and unit-tangent spline
(`tan_spline`), followed by `par_v_0`, `par_v_1`, `offset_type` (`0x00`), and
a closing `0xe3`. Each spline carries its `<id> <type> 0xe2 <flip> <tan_cond>`
header, an optional `0xfc <n>` point-count override (inheriting `n` from the
preceding `fillet_srf` instance when omitted), `3*n` control points, endpoint
or per-point tangent vectors (`3*2` for `tan_cond` in `{0, 3}`, or `3*n` for
`tan_cond == 4`), optional `0xf7 <ref>` / `0xf8 <n>`, and `n` shared station
parameters. Scalar tokens inside `fillet_srf` streams use the full `0x00..=0xdf`,
`0xe4..=0xe7` repeat-run, and `0xea`/`0xec`/`0xed`/`0xee` encoding with
DICT prefix `0xa4` mapped to IEEE high bytes `0xbfc0`. The grouped lattice
prefixes `0x19..=0x4a` use the five forms of §9.1, including form 3 as
`lead x y z 00 00 00 00`.
A complete placed carrier requires all three evaluable splines,
their parameter domain, and a unique instance chart. The axis tangent has
unit length and is perpendicular to the radius vector over the domain.
The `shrsrf_data` field identifies a separate serialization form; its name
alone does not define an inline spline triplet or a shared-object target.

Surface contours define trims independently of the carrier equation. Each
contour has an external or internal traversal role and an ordered boundary
cycle. Feature affected-geometry, affected-edge, contour-ID and generated-entity
arrays do not substitute for spline coefficients or ordered trims.

A complete `splsrf` interpolation surface contains `i_points`,
`end_u_tangts`, `end_v_tangts`, `end_uv_deriv`, `u_params`, and `v_params`.
If `u_params` has `U` values and `v_params` has `V` values, `i_points` contains
`U * V` vectors in u-major order. `end_u_tangts` contains the `V` derivatives
at the lower-u boundary followed by the `V` derivatives at the upper-u
boundary. `end_v_tangts` contains the `U` derivatives at the lower-v boundary
followed by the `U` derivatives at the upper-v boundary. `end_uv_deriv`
contains the lower-v and upper-v mixed derivatives at the lower-u boundary,
then the corresponding pair at the upper-u boundary.

Both parameter arrays are strictly increasing. Each direction is a clamped
cubic interpolation basis. Its control count is the sample count plus two; its
full knot vector repeats the first parameter four times, contains each interior
sample parameter once, and repeats the final parameter four times. Position,
endpoint first-derivative, and corner mixed-derivative equations determine the
non-rational tensor-product control net. The stored points and derivatives are
model-space values.

### 3.4 Planes

Plane row bodies contain envelope/domain data, `local_sys f9 04 03`, and a row/topology tail.
The next `srf_array` row of any surface family bounds the plane row. Compound
closes after that row do not terminate the plane envelope or local-system body.

A complete positional plane row stores two scalar groups. The first group has
exactly ten finite slots: `u0, v0, u1, v1`, XYZ minima, and XYZ maxima. An
optional `f7 <nonzero-canonical-reference>` follows these slots. The reference
occupies no scalar slot. An `e3` closes the envelope. The second group has
exactly twelve finite slots: a row-major 3x3 rotation and its XYZ origin.
Its field ends with `e3`, `e1 e3`, `e1 f7 <nonzero-canonical-reference> e3`,
or `e1 e1` before an `e3` or a named record. Scalar payload bytes retain their
full width when they contain a control-byte value.

The first positional instance can instead store
`e0 00 "srf_prim_ptr(plane)" 00 e3 e0 02 "local_sys" 00 f9 04 03`
between its envelope slots and its frame slots. The frame then ends with
`f1 f7 <nonzero-canonical-reference> e3`.

The complete row uses the following scalar tokens in both groups:

| Token | Value |
| --- | --- |
| `00`, `01`, `02` | Next byte selects `04`, `0c` (0.1), `0f`, or `10`; one, two, or three bytes replace its low bytes |
| `04` | Largest binary64 value below one |
| `0d`, `0e`, `0f`, `10`, `18` | 0.25, 0.5, 1, -1, 0 |
| `19..31` | Positive five-head lattice |
| `32..4a` | Negative five-head lattice |
| `4b..a3`, `a5..df` | Signed DICT high word and six payload bytes (§2.3) |
| `e4`, `e5`, `e6` | Previous value one, two, or three times |
| `e7 <count>` | Previous value a positive canonical compact count of times |

For a lattice head, divide its distance from `19` or `32` by five. The quotient
adds to the first IEEE byte, `3c` or `bc`. Remainder zero reads seven payload
bytes. Remainder one reads two bytes and repeats the second through the end of
the IEEE image. Remainders two, three, and four read two, three, and six bytes;
the remaining IEEE bytes are zero. The image is big-endian binary64. Thus `41`
stores `bf <tail7>` and `28` stores `3f <tail7>` in this complete row grammar.
A leading `0e` is the first parameter bound. Each repeat has a preceding value
in its own group and ends within that group.

The matrix columns are unit vectors and are mutually orthogonal within
`1e-9`; `(U × V) · N` differs from one by at most `1e-9`. Column zero is the
first parameter direction, column one is the second, and column two is the
plane normal. Mapping the four rectangle corners through the frame reproduces
the stored XYZ minima and maxima within `1e-9 * max(1, |stored|)` per coordinate.
The frame origin places the plane and defines the chart origin. The face
outward normal is column two for row orientation `01` and its opposite for `f6`.

Boundary types `06` and `f6` also permit a point box: all three stored minima
equal their corresponding maxima, independently of the mapped rectangle.
The frame origin places this plane. The point box supplies no plane offset.
A complete row keeps its envelope values through literal reconciliation.
The row's own tokens state every sign, so this reading applies when a reading
of the same bytes in another lane gives a different chart that also passes the
envelope check.

The following envelope-only productions apply to rows without a complete
admitted envelope and rotation pair.

A standard positional envelope is exactly ten contiguous scalar slots: four
two-dimensional domain bounds followed by two model-space corner triples. A
leading-compact envelope is `0e` followed by exactly nine contiguous scalar
slots: three prefix values followed by the two corner triples. Each layout
consumes its complete compound-bounded body. A standard envelope can end with
`f7 0c` after its ten scalar slots. That terminal reference occupies no scalar
slot and does not change the scalar language. A compact envelope can instead be
the unique terminal nine-slot scalar frame after a nonempty structural prefix.
Bytes outside these layouts do not form a plane envelope.

A standard positional envelope admits a complete surface-row literal production
and a bounded stateful production. In the literal production, `0f` is zero,
`0d` is positive one quarter, `0e` is positive one half, and `e4` is positive
one. A complete literal production supplies the envelope when the stateful
production cannot consume its ten slots. A leading `e4`
therefore admits a literal positive unit. A four-unit stateful domain prefix
also admits the literal production; this includes four initial `0f` bytes.
When the stateful envelope conflicts with an available local frame, a literal
envelope that agrees with that frame supplies the coordinates. A bare `04`
literal in either production is `3f ef ff ff ff ff ff ff`, the largest double
below one. In every slot of either production, `2d <tail7>` is `40 <tail7>` and
`46 <tail7>` is `c0 <tail7>`. For an
axis-aligned frame, both corner coordinates on its normal axis equal the
frame origin coordinate. For an inclined frame, the four mapped UV corners
have the stored XYZ bounding-box extrema. An envelope without a complete
frame can establish one held-coordinate plane from its corner relations. An
oblique standard envelope whose following local system carries an angular
rotation that reproduces those extrema also proves the envelope close. A
held-coordinate envelope in the nonvisible `NovisGeom` namespace transfers
under its `NovisGeom` surface identity when no visible row owns the identifier,
with the neutral positive basis reference direction as its chart.
The selected values and tokens supply native records and carrier placement.

In the stateful production, `18` is zero, `0f` is positive one, `10` is negative one,
`0d` is positive one quarter, and `0e` within the scalar stream is positive one half. `e4`, `e5`, and `e6` repeat
the preceding scalar one, two, and three times. The first scalar is a literal.
Every literal replaces the preceding value. Repeats carry across domain-bound
and corner-coordinate boundaries but cannot exceed the complete declared
extent. Explicit scalars use the signed first-coordinate lane, including
positive `2d`, negative `46`, and the positive DICT exponent lattice at every
slot. The fixed-width `ec <tail7>` form reconstructs the eight-byte image
`<tail7> 00` in this lane. The ten-slot angular-stream scalar production of §4.1.1 is read
first when it consumes the complete envelope, including constant-replacement
heads and counted `e7` repeats; a bare `0d` in these ten slots is positive one
quarter. Otherwise the stateful production supplies the ten slots. The leading-compact and structural-prefix terminal nine-slot frames retain the
surface-row literal grammar and its compact positive-quarter and positive-half
literals. Their structural prefixes are not scalar values.

`local_sys` has twelve scalar slots. Plane rows use the following storage forms.
Specialized support-frame bodies expand their direction values into three
support triples.

A compact rotation body stores a row-major 3x3 rotation matrix followed by
three model-space origin coordinates.
In the nine direction slots, `0f` is positive one, `10` is negative one, and
`18` is zero. `e4`, `e5`, and `e6` repeat the preceding scalar one, two, and
three additional times. At least one repeat occurs in the direction matrix.
Origin literals also include `0e` positive one half.
The complete compact rotation production takes precedence over specialized
support images with the same control-only direction stream.
A repeat requires a preceding scalar and must end within slot eleven. It can
cross the matrix/origin boundary. The expanded body has exactly twelve finite
slots and consumes its complete field boundary.

In a compact rotation, a terminal direction-slot `e7 <count>` repeats the
preceding zero through the remaining direction and origin slots. The count
is a positive canonical reference integer. The run completes exactly twelve slots at the field boundary. This counted zero-run production precedes the sequential
support-triple production's inherited-slot reading.

Each compact-rotation matrix column is a signed model basis vector. Column zero
is the first parameter direction, column one is the second parameter direction,
and column two is the plane normal, which equals the cross product of the
first two columns. A compact support body whose middle column is zero and whose
outer columns are equal-length orthogonal directions uses the matrix-column
layout instead: column zero is its parameter direction, column one is the
zero-rank column, and column two is its stored plane normal. Slots nine through
eleven are the parameter-chart origin. Origin scalars use the signed
first-coordinate lane at all three positions, including positive `2d`, negative
`46`, and the positive DICT exponent lattice. Plane-support origin slots also
read constant-replacement heads `00..02`; selector `0c` states 0.1 and replaces
the low one, two, or three IEEE bytes.
The repeat tokens keep their repeat meaning in the origin slots; `18` is an
explicit zero there. The fixed-width `ec <tail7>` origin literal reconstructs
the eight-byte IEEE-754 image `<tail7> 00`. Origin slots also read the
stateful plane lane's constant-replacement heads `00..02`.

The surface-row frame lane and the stateful plane scalar lane share these
tiny-magnitude literals. A three-byte form `<prefix> XX YY` reconstructs a
double from `(byte0, XX, fill...)`.

| Prefix | `byte0` | Fill                  |
| ------ | ------- | --------------------- |
| `1a`   | `3C`    | `YY` repeated 6 times |
| `1b`   | `3C`    | `YY 00 00 00 00 00`   |
| `1f`   | `3D`    | `YY` repeated 6 times |
| `20`   | `3D`    | `YY 00 00 00 00 00`   |
| `33`   | `BC`    | `YY` repeated 6 times |
| `34`   | `BC`    | `YY 00 00 00 00 00`   |
| `38`   | `BD`    | `YY` repeated 6 times |
| `39`   | `BD`    | `YY 00 00 00 00 00`   |

In the surface-row frame lane, `37 <tail7>` reconstructs `3c <tail7>`, and
`36 <tail6>` reconstructs `bc <tail6> 00`. In the stateful plane lane,
`3c <tail7>` reconstructs `be <tail7>`. `00 04 <low>` reconstructs
`3f ef ff ff ff ff ff <low>`, as in the angular stream (§4.1.1). The
stateful plane lane also reads constant-replacement heads `00..02`: selectors
`04` (largest double below one), `0c` (0.1), `0e` (0.5), `0f` (1.0), `10`
(-1.0), and `18` (0.0) replace the low one, two, or three IEEE-754 bytes with
the following bytes. The structural triples `00 0c 98` and `00 0c 9a` retain
their structural roles.

An angular-stream plane rotation stores nine row-major direction slots and
three origin slots through the angular stream defined in §4.1.1. In the nine
direction slots, `41 <tail7>` reconstructs `bf <tail7>`, and its repeated
slots form a sign group. The direction signs are resolved to a right-handed
frame; when an axis-column plane admits several right-handed sign assignments,
the one closest to the positive `3f` reading is kept, and the envelope witness
otherwise selects among the assignments. At least one direction literal uses
`00` or a scalar opener in `19..df`. A direction
repeat ends within the nine direction slots. Origin repeats inherit the
preceding direction or origin scalar. A rotation without an envelope witness
has one matrix column that agrees component by component with a signed model-X
or model-Z basis vector within `1e-9`. For columns
`U`, `V`, and `N`, each squared norm differs from one by at most `1e-9`,
each pairwise dot product has magnitude at most `1e-9`, and
`(U × V) · N` differs from one by at most `1e-9`. Column zero defines the
parameter reference direction, and column two defines the plane normal.
The final three finite slots define the chart origin. The complete bounded
field contains exactly twelve slots.

The plane's envelope arbitrates between this rotation and the plane
support-frame productions. The envelope opens with ten angular-stream scalars
`u0, v0, u1, v1`, XYZ minima, and XYZ maxima; later linkage bytes are not read.
A reading reproduces the envelope when its four chart corners
`origin + u * first + v * second`, for `u` in `{u0, u1}` and `v` in `{v0, v1}`,
have exactly the stored XYZ minima and maxima, each within `1e-9` scaled by
`max(1, |stored|)`. For this rotation `first` is column zero and `second` is
column one; for a production, `first` is its first parameter direction and
`second` is the plane normal crossed with `first`. When a production admits the
body and the rotation reproduces the envelope while the production's chart does
not, the rotation replaces the production's reading. When both charts
reproduce the envelope with different origin, first direction, or normal
(components within the same scaled `1e-9`), neither is chosen: the plane keeps
no local-system frame and one loss is recorded; the generic
unresolved-local-system loss is not added for the same row and offset. When no
production admits the body, a complete rotation is read without an envelope
check. A body that no production admits and whose rotation fails the
complete-field admission yields no frame, and one loss attributes it.

A complete positional compact rotation frame can end with
`e1 f7 <nonzero-canonical-reference>` before its compound close. The `e1`
closes the frame. The following reference occupies the linkage field after
that close. Its complete canonical identifier ends at the compound boundary.
The scalar frame and linkage retain their separate byte extents.

A floating rotation body has the same row-major matrix and three origin
slots. Its nine direction slots contain at least one `19 <tail7>` or
`32 <tail7>` scalar. These scalars reconstruct the big-endian IEEE-754 binary64
images `3c <tail7>` and `bc <tail7>`, respectively. The other direction tokens
are `0f`, `10`, `18`, and `e4..e6`. Direction repeats end within the ninth
slot. The matrix columns are unit vectors, are mutually orthogonal, and have
positive handedness. Each origin slot uses the signed first-coordinate lane,
with `19` and `32` carrying the same floating meaning. The short origin forms
`1b b1 b2` and `34 b1 b2` reconstruct `3c b1 b2 00 00 00 00 00` and
`bc b1 b2 00 00 00 00 00`. The complete body consumes twelve finite slots
at its field boundary. Column zero is the chart reference direction, column
one is the second chart direction, and column two is its normal or axis.

An `ActDatums` plane row with boundary type `00` and a nonzero
`next_geom_ptr` belongs to the material surface chain. Its complete local
system defines its own chart. The row and parameter body have unique source
identities. Its successor is a unique visible surface with the same `feat_id`.
The plane identifier remains in the `ActDatums` namespace.

A generic direct-normal body stores a parameter
direction, an exact zero-rank triple, and a stored plane normal. A generic zero-rank
coordinate-first body starts with a coordinate scalar, not one of the control
openers `0e`, `0f`, `10`, or `18`, except for a compact support body whose
middle column is zero and whose outer columns are equal-length orthogonal
directions; that compact form uses the matrix-column layout. The body contains
an `18` zero-slot prefix at a scalar-token boundary. Its slots 0 through 8 store
the first three rows of a 3x3 matrix in row-major order. In that form, columns
zero, one, and two are the parameter direction, zero rank, and stored plane
normal. The complete rigid-matrix production stores a full right-handed
matrix. These forms use the same origin slots.

```text
support-triple form:
slots 0..2    first support direction
slots 3..5    second support direction or [0, 0, 0]
slots 6..8    third support direction

direct-normal form:
slots 0..2    parameter direction
slots 3..5    [0, 0, 0]
slots 6..8    stored plane normal

coordinate-first matrix form:
slots 0, 3, 6    parameter direction column
slots 1, 4, 7    zero-rank column
slots 2, 5, 8    plane-normal column

all forms:
slots 9..11   support-frame origin
```

In a generic zero-rank coordinate-first matrix body, the middle column is exactly zero. The
parameter and normal columns are finite, nonzero, equal-scale, and
orthogonal. Normalize those two stored columns to obtain the plane chart. A
body that does not meet these conditions does not establish a matrix chart.

In a direct-normal body, the zero-rank triple is exactly zero. The parameter
direction and stored normal are finite, nonzero, equal-scale, and orthogonal.
Normalize both triples to obtain the plane chart. Use the stored normal as the
plane normal; do not replace it with a cross product.
When a direct-normal frame and its z-mirrored parameter-direction and normal branch
define distinct planes, complete direct, prototype, and two-chart pcurve
endpoint pairs are equivalent branch witnesses. Admit the unique branch whose
chart endpoints lie on the adjacent face carrier. No compatible or multiple
compatible branches leave the stored frame unresolved.

An `fc 05` cylinder cap-pair is an independent placement witness for a stored
frame. When its adjacent plane has no unique branch under the normal rule,
construct the additional candidate obtained by negating only the stored
origin's z component. Retain that candidate only when its plane is tangent to
the witnessed cylinder and exactly one stored-frame candidate satisfies that
tangency. Without this cylinder witness, the stored origin is unchanged; a
direction/normal mirror does not imply an origin mirror.

For a cap pair with two or more placed cap planes, the cap-plane axial origins
and the corresponding row-frame cap ordinates establish the cylinder's native
parameter chart. The absolute model-space span and row-frame span must be equal
and nonzero. Their signed ratio is the model-space axis direction. For each cap,
`origin_axis = cap_origin_axis - axis_sign * cap_ordinate` establishes the
model-space coordinate of native parameter `v = 0`; all cap pairs must produce
the same value. Missing caps, a zero span, unequal spans, or inconsistent
parameter origins leave the native chart unresolved. This witness establishes
the axis placement; the circle's angular parameter sign does not select the
axial direction.

A cap circle and a reference circle of the same curve can place one cylinder at
two positions. The position that touches more adjacent planes is used. When the
count is equal, the cap circle is used and the loss
`geometry.cylinder-position-assumed` names the cylinder.

In a support-triple body, the slots are:

```text
slots 0..2    support direction or [0, 0, 0]
slots 3..5    support direction or [0, 0, 0]
slots 6..8    support direction or [0, 0, 0]
slots 9..11   support-frame origin
```

Within slots 0 through 8, slots whose ordinal is divisible by three use the
signed first-coordinate lane and the other slots use the signed
second-coordinate lane. These component lanes take precedence over the generic
positional-row scalar lane. In support-triple storage, the first lane is the
first component of each support triple. In coordinate-first matrix storage, it
is the first matrix column. `18` immediately before a complete coordinate
token occupies one zero slot; the coordinate begins the next slot.

Every twelve-slot local-system production consumes its complete bounded body.
For a positional plane row, the local-system compound close is the `e3`
immediately after a complete admitted twelve-slot frame, including its defined
terminal marker. An `e3` inside a scalar payload is data. A terminal `e1` after
a complete frame is a null row-tail marker and occupies zero scalar slots.

In the coordinate-first matrix form, an `18` at a scalar-token boundary before
the next decodable coordinate occupies one zero slot. A terminal `18` occupies
one zero slot. The compact support images expand under their complete
support-triple production, except a compact body whose middle matrix column is
zero and whose outer columns are equal-length orthogonal directions, which uses
the matrix-column layout. They do not otherwise select the generic zero-rank
matrix production.

The seven-byte compact image `A 18 e5 B 18 e5 C`, where each of `A`, `B`,
and `C` is `0f` or `10`, names a model-Z plane-normal frame. In a positional
plane row, it expands to a direct-normal frame with the model-X parameter direction, a
zero middle triple, and the model-Z normal. `A = 0f` selects positive model X
and `A = 10` selects negative model X. `C = 0f` selects positive model Z
and `C = 10` selects negative model Z. `B = A * C` under those signed-unit
values; another middle sign does not establish this compact frame.

The compact diagonal image's middle-sign relation holds in 410 images across
53 files, with zero failures and zero unevaluable images.

The positional plane image `18 e4 A 18 0f 18 C 18 e4` has opposite signed unit
tokens `A` and `C`. `A` selects the model-X normal and `C` selects the model-Z
parameter direction: `0f` is positive and `10` is negative. Its support-triple
form contains that parameter direction, a zero middle triple, and positive
model Y. Its following origin production supplies exactly three coordinates.

In a compact plane origin, `18` is zero, `0f` is positive one, `10` is
negative one, and `0e` is positive one half. `e4`, `e5`, and `e6` repeat the
preceding stored scalar one, two, and three times. The preceding value carries
from the direction production into the origin. It is `C` for the model-Z
image and zero for the model-X and model-Y images. Each subsequent literal
replaces that preceding value. A repeat cannot cross the three-coordinate
origin boundary. Other literals use the signed first-coordinate lane at every origin coordinate.

The positional plane Y-rotation production stores these rows before its origin:

```text
[a, 0, b]
[0, s, 0]
[c, 0, d]
```

The zero components are literal `18` bytes. The middle row is `18 0f 18` for
`s = +1` or `18 10 18` for `s = -1`. The four other direction components are
nonzero explicit scalars with openers `41`, `45`, `71`, or `b9` in their
signed coordinate lanes, prefix `a4 <tail6>` mapped to IEEE high bytes `bf c0`,
or any seven-byte DICT prefix `4b..=df` in §2.3 (excluding `71`, `a4`, and `b9`).
Other DICT direction forms that do not form an orthonormal Y-rotation belong to
the generic support-frame production. The compact paired
`4e` component in slot 6 and compact negated `50` component in slot 8 belong
to the generic support-frame production. Unit, orthogonal direction columns
establish the Y-rotation prefix before its origin is read. All three matrix columns are finite unit
vectors, mutually orthogonal, and right-handed. The first column is the
parameter direction and the third column is the plane normal. The middle row
is a signed unit row. The origin production supplies
three coordinates. Its literals use the signed first-coordinate lane, including positive `2d`, negative
`46`, and the positive DICT exponent lattice. Origin repeat tokens retain the
preceding scalar value, initially `d`. The complete production must consume
exactly twelve scalar slots and its bounded body. An invalid rotation,
incomplete origin, or trailing bytes do not establish a plane frame.

The zero-origin compact plane body `18 e4 0f e4 18 e5 0f 18 e6` expands to
rotation rows `[0, 0, 1]`, `[1, 0, 0]`, and `[0, 1, 0]`, followed by origin
`[0, 0, 0]`. Its first parameter direction is positive model Y, its second
parameter direction is positive model Z, and its normal is positive model X.

When the support-frame guard holds, derive the support-triple normal as:

```text
first, second = the unique equal-scale orthogonal pair in stored order
normal = normalize(cross(first, second))
```

The remaining support triple can be zero or nonzero. A second equal-scale
orthogonal pair makes the frame ambiguous. A residual magnitude between
`1e-9` and `1e-6` is not a zero triple and leaves the frame unresolved.
`outline f9 02 03` stores two XYZ corners. It supplies the extent of a plane
row whose positional body has no complete envelope. In these positional scalar lanes,
`73` and `bb` each begin a seven-byte scalar token. Equal six-byte tails
give opposite values with equal magnitude. A preceding standalone `18` leaves
the complete scalar token unread.

When the outline independently holds exactly one model coordinate, a complete
support frame may instead store one nonzero triple parallel to that held axis,
one nonzero triple perpendicular to it, and one zero triple. The parallel
triple confirms the plane normal role. The perpendicular triple is the
parameter-space reference direction. The frame origin must lie on the held
plane. A support triple that is neither parallel nor perpendicular leaves the
chart unresolved.

In the frame-bound held-coordinate outline form, the support frame establishes
the normal and parameter direction. The matching held outline coordinate,
including its shortened terminal form, establishes the plane offset. The plane
chart projects local-system slots 9 through 11 onto that plane, replacing only
their normal component with the held coordinate. Equality on another outline
axis collapses the nominal outline to a line; it does not define a competing
plane equation because the support-frame normal has already selected the plane
axis.

When exactly one coordinate is held constant across both corners, its axis is the positive basis normal and its value is the model-space plane offset. The other two coordinate pairs need only be known to be distinct; their magnitudes are not required. In the absence of a complete local-system chart, the first positive basis direction perpendicular to the normal is the neutral parameter reference direction. The neutral reference direction supplies an export chart. Native pcurve
coordinates require a complete stored local-system chart. A complete local-system chart takes precedence. For the first instance of a named plane prototype, a complete prototype `local_sys` that places the same plane is that chart. When it places another plane, the outline gives the plane and the loss `geometry.plane-outline-assumed` names it. Zero or multiple held coordinates do not establish a plane equation from the outline.
The held coordinate establishes only the plane equation. It does not establish
the parameter-chart origin or either parameter direction. The same limit holds
for two positional outline corners without a complete local system, and for a
plane whose equation comes from the solved vertices and curves of its boundary.
A pcurve or two-chart sample path on such a plane gives no model point.

A compound-close positional plane body can carry the two model-space outline
corners as one contiguous six-scalar frame immediately after `00 0c 9a`, even
when structural bytes separate earlier scalar frames. Slots zero through two are the first XYZ corner and
slots three through five are the second. Exactly one equal coordinate defines
the held axis and offset under the same plane rule. Zero or multiple equal
coordinates leave the plane unresolved.

An auxiliary-corner positional plane body has a three-byte prefix, one
seven-byte scalar, an eight-byte control payload, and a terminal frame of seven
contiguous scalars. The first terminal scalar is auxiliary. The remaining six
are two XYZ corners and use the same unique-held-coordinate plane rule.
Outside the complete ten-slot standard envelope production, an
`f7 0c`-terminated auxiliary-corner form stores a final contiguous frame of
seven through ten scalars immediately before that terminator. The terminal
seven slots consist of one auxiliary scalar followed by two XYZ corners.
Earlier slots and control fields do not participate in the corner coordinates.

A first-coordinate-lane positional plane body stores two XYZ corners as six
contiguous scalars immediately after `00 0c 9a`; `a0` can immediately precede
the marker. The frame reaches the bounded body end or is followed only by
`f7 0c`. The first coordinate of each corner uses a negative token from the
tabulated-cylinder first-coordinate lane; the two slots can independently use
that lane's seven- and eight-byte forms. Negating each stored value gives its
model-space X coordinate. The other four slots use the positional surface-row
scalar lane and give the two YZ coordinate pairs. The resulting corners use
the unique-held-coordinate plane rule.

For a generated section plane selected through the parent-datum rule, multiple
held envelope coordinates are filtered against the orientation plane. The
unique perpendicular held axis defines the section plane.

For an axis-aligned plane, the held-coordinate outline defines the placed plane
equation. An axis-aligned `local_sys` support frame without that outline does not
establish the model-space offset outside its generating feature.
When an axis-aligned `local_sys` normal selects an outline coordinate whose two
stored tokens are equal, that coordinate supplies the plane offset. The other
outline coordinate pairs may be equal or unresolved because the support frame
already fixes the plane orientation.
A shortened standard outline can store the four bound scalars and first XYZ
corner followed by one terminal scalar token. The terminal token occupies the
coordinate selected by the axis-aligned support-frame normal. It establishes
the held coordinate when its exact token image equals that coordinate's token
in the first corner; the other two coordinates of the second corner are absent.

A uniquely identified plane surface row is placed by its native face topology
when a uniquely identified boundary circle or ellipse has a model-space
carrier, when two distinct model-space boundary lines determine a plane, or
when at least three distinct solved boundary vertices are non-collinear. The
conic's center and axis, the line directions and origins, or the vertices'
cross product define the plane. Every independently defined boundary plane,
every boundary line, and every solved boundary vertex of that face must agree.
Duplicate surface or curve identities, a line set with no distinct pair,
collinear vertices, or conflicting boundary evidence leave the carrier
unresolved.

A topology face identifier absent from the surface rows, or whose visible
surface row has unresolved geometry, takes a model-space cylinder carrier when
its uniquely identified boundary carriers contain at least two coaxial
equal-radius circles with distinct axial centers and at least one boundary line
parallel to that axis at the same radius. Every circle center lies on the common
axis, every circle and line has the common radius, and the line boundary
carriers agree on the frame. A visible surface row with a solved carrier is not
replaced. A boundary line with a complete pcurve endpoint pair on that face
fixes the axis sign, reference direction, and axial origin: the pair has one
constant `u` and distinct `v` values, the endpoint order follows the solved edge
endpoints and the topology direction flags (`01 f6` preserves the side-0
start/end order; `f6 01` reverses it), and the radial direction at the first
endpoint equals the reference direction rotated by `u` about the axis. When the
surface row is absent, the face orientation follows the signed area of the
boundary loop in the unwrapped cylinder chart; a positive area is reversed and
a negative area is forward. When the surface row exists, its stored orientation
is kept. Missing circles, conflicting axes, radii, or chart witnesses leave the
carrier unresolved.

A `crv_array` edge whose two face references resolve to nonparallel placed
planes has the exact model-space carrier given by their intersection line. Its
direction is the normalized cross product of the plane normals; its origin is
the minimum-norm point satisfying both plane equations.

When both face references resolve to placed planes that define one plane, the
plane pair does not place the edge. When both endpoint vertex orbits have
solved points, the edge carrier is the line through the two points if one of
the two faces has a chart path that is straight and whose first and last points
map through that face's placed chart onto the two solved points in exactly one
order. The chart paths are the faces' pcurve endpoint pairs and two-chart
pcurve rows. A path that maps onto neither order is not evidence. Coincident
solved points or no such path leave the edge unresolved.

When both face references resolve to placed cylinders that define one
cylinder, the cylinder pair does not place the edge. When both endpoint vertex
orbits have solved points on that cylinder and the displacement between them is
parallel to its axis, the edge carrier is the generator line through the two
points. When the faces supply no chart path, the solved endpoints alone
place the generator line. When they supply chart paths, at least one path must
have one `u` value and map its first and last chart points through that face's
placed chart onto the two solved points in exactly one order. Coincident solved
points, points off one generator, or chart paths that map onto neither order
leave the edge unresolved.

When both face references resolve to placed spheres that define one sphere and
a sibling edge between the same two faces already has a solved circle through
both solved endpoints of this edge, that circle is the edge carrier. The
sibling circle is compared and returned in source units before length scaling.
No sibling circle, several disagreeing sibling circles, or an endpoint off the
sibling circle leave the edge unresolved.

An edge between two placed cone charts has a straight generator carrier when
each chart supplies a unique constant-angle path with distinct axial endpoints,
both paths map their endpoints to the solved edge vertices in one order, and
their mapped midpoints agree with the midpoint of those vertices.

Two perpendicular cylinders with radii `R > r` and axis separation `R - r`
have a rational quartic intersection. A complete two-chart path selects a
bounded branch when both charts map each sample to the same point, the samples
follow one monotone branch, and the first and last samples match the solved
edge endpoints in one order. The corresponding cylindrical pcurves are polar
projections of the quartic on each placed cylinder.

Two equal-radius cylinders with intersecting, nonparallel axes meet on two
ellipses in planes through their common axis intersection. A complete
two-chart path selects a bounded elliptic arc when both charts map each
sample to the same point, the samples select one ellipse and progress
monotonically through less than half a turn, and the first and last samples
match the solved edge endpoints in one order. A rational quadratic represents
the selected arc; its cylindrical pcurves are polar projections.

Any other pair of placed cylinders with nonparallel axes can meet on a sampled
carrier selected from a complete two-chart path. The axes must satisfy
`1 - (axis1 . axis2)^2 > 1e-12`. Both charts must map every interior sample to
the same point. At the first and last samples, when the two chart images differ,
one chart image must agree with a solved edge endpoint and that solved edge
endpoint is the sample's model point. The angle parameter is taken about the
smaller-radius cylinder's axis; when the radii are equal within `1e-9` scaled
by the larger radius, the other cylinder's axis is tried when the first axis
does not satisfy the sample conditions. The samples must have strictly monotone
angles about the selected axis with positive step greater than `1e-10` in one
consistent direction. Evaluating the cylinder equation of the other cylinder
at each angle gives two axial roots; exactly one root branch must match every
sample within `4e-9` scaled by the largest model coordinate, and the sample
order must match the solved edge endpoints in one order. The carrier is a
clamped cubic B-spline interpolating that root branch at 129, 257, or 513
uniform angle stations, with endpoint tangents scaled by the angle span. The
first station count is accepted when every stored sample agrees with the
spline within the scaled model tolerance and every interval midpoint lies on
both cylinders within `1e-10` scaled by the midpoint coordinates. Both
cylindrical polar pcurves must project successfully; a pole on the negative
radial seam is kept when the arc's poles stay on one sign side. A pair or a
sample path that does not meet these conditions has no root-branch carrier. The
edge then takes the sampled carrier of a placed face pair, described below.

A placed circular cone and a placed cylinder with parallel axes can meet on a
sampled carrier selected from a complete two-chart path. The cone must have
ratio one and both axes must be parallel within `1e-9`. Both charts must map
every sample to the same point within `1e-5` relative to the largest
coordinate. The samples must have strictly monotone angles about the cylinder
axis with positive step greater than `1e-10` in one consistent direction.
Exactly one sign branch of
`radius + axial * tan(half_angle) = ±distance_to_cone_axis` must match every
sample within the same stored-sample tolerance, and the sample order must
match the solved edge endpoints in one order. The carrier is a clamped cubic
B-spline interpolating that branch at 129, 257, or 513 uniform cylinder-angle
stations, with endpoint tangents scaled by the angle span. The first station
count is accepted when every stored sample agrees with the spline within the
scaled model tolerance and every interval midpoint lies on the cylinder and
the cone within `1e-10` scaled by the midpoint coordinates. Both polar surface
pcurves must project successfully. A pair or a sample path that does not meet
these conditions has no root-branch carrier. The edge then takes the sampled
carrier of a placed face pair.

A placed NURBS or analytic face pair with a complete two-chart path selects a
sampled carrier when both charts map every stored sample to one point within
`1e-5` relative tolerance, the first and last samples match the solved edge
endpoints in one order, and one face parameter is strictly monotone through
the samples. The carrier parameter is that monotone parameter. The other face
parameter solves the residual equation of its surface at each station: a
plane uses signed distance along its normal, a right circular cylinder uses
radial distance minus radius, and a circular cone uses radial distance minus
the absolute radius plus axial height times the half-angle tangent. A secant
and Newton solve finds the root. A tangent contact whose first derivative is
at most `1e-3` scaled uses a local quadratic vertex solve. The bound of a
NURBS face is its complete knot interval; the bound of an analytic face
extends the sample coordinate range by the larger of `0.25` and half of
either sample span. The
carrier is a clamped cubic B-spline at the first station count in
`{32, 64, 128, 256}` that satisfies all stored samples within `1e-7` relative
tolerance, matches the solved intersection at every interval midpoint within
`1e-7` relative tolerance, and keeps every midpoint residual within `1e-6`
scaled tolerance. Endpoint tangents use the five-point fourth-order
difference. When both faces are analytic, the monotone parameter of either face
is tried. A refused pair, sample path, or station count leaves the
edge carrier unresolved.

The two cylinder parameter envelopes also select an elliptic arc when each
angular interval spans less than half a turn, both solved edge endpoints lie
on both bounded cylinders, and exactly one arc shorter than half a turn stays
within both angular and axial intervals. The axial interval contains the arc's
endpoints and every interior axial extremum.

When a plane is parallel to a placed cylinder axis and cuts the cylinder
strictly inside its radius, their intersection is two generator lines parallel
to the axis. The edge's paired half-edge incidences bind its two endpoint
vertex orbits. If both orbits have unique placed coordinates and exactly one
generator contains both coordinates, that generator is the edge carrier. Zero
or two matching generators do not select a carrier.

A topological vertex orbit with three linearly independent placed incident
planes is their unique intersection point. Additional incident placed planes
must contain the same point; otherwise the orbit has no placed vertex.
A tangent plane and sphere determine their single contact point. Two externally
or non-concentrically internally tangent spheres likewise determine their
single contact point. These two-carrier contacts define a topological vertex
without requiring a third carrier. Every additional incident carrier must
contain the same point.

### 3.5 Loop namespace: `lo_array`

`lo_array` is a native loop-roster namespace. Its records are retained as
native data; their semantic joins to faces, contours, and curve topology are
not defined by this namespace.

| Item                  | Rule                                                            |
| --------------------- | --------------------------------------------------------------- |
| ND frame header       | `lo_array\0 f3 f8 <count> f7 <class> fb e3`                    |
| DEPDB frame header    | `lo_array\0 f2 f8 <count> f7 <class> fb e3`                    |
| Bare frame header     | `lo_array\0 f8 <count> f7 <class> fb e3`                       |
| Named prototype       | Required fields `lo_id`, `lo_type`, `lo_subtype`, `feat_id`, `attributes`, `direction`, `next_lo_ptr`, and `object_data`; close `f1 f7 <class> e3` |
| Positional row prefix | `<lo_id_ci> <lo_type_ci> <lo_subtype_ci> <feat_id_ci> <attributes_ci> <direction_ci> <next_lo_ptr_ci>` |
| Positional row body   | The bounded bytes after the prefix through the row-close `e3`. |

All seven positional prefix fields use compact integers in this lane,
including attributes. Its storage tiers are `00..7f`, `80..bf XX`, and
`c0..df XX YY`, with values `head`, `(head - 80) * 256 + XX`, and
`(head - c0) * 65536 + XX * 256 + YY`, respectively. This prefix grammar
does not widen unrelated PSB reference or numeric lanes.

A counted object body or typed auxiliary production can contain nested
compound closes. Its first `e3` does not establish the enclosing row end.
Consume the complete owned object and auxiliary productions before assigning
that boundary; retained prefix fields alone do not prove a complete row.

`<count>` is the frame slot extent. The frame ends at the next `crv_array`,
`lo_array`, `qlt_array`, or `srf_array` label. A complete positional row must
have all seven prefix fields and a row-close `e3`. Rows are retained only
while their count does not exceed the frame extent, or where §3 selects the
rows of an overfull frame. An unresolvable row boundary or any other overfull
frame withholds the affected positional rows. The row body is retained as exact
native bytes and has no neutral loop meaning.

## 4. Curve namespace: `crv_array`

`crv_array` provides edge identifiers, half-edge topology, type bytes, and pcurve records.

| Item                   | Rule                                                           |
| ---------------------- | -------------------------------------------------------------- |
| ND count               | `crv_array\0 [f3] f8 <count>`                                  |
| DEPDB count            | `crv_array\0 f2 f8 <count>`                                    |
| Positional row header  | `<crv_id_ci> <type_byte> <feat_id_ci> <dir0_flag> <dir1_flag>` |
| Standard suffix        | `[F0, F1, E0, E1, R0, R1] e3`                                  |
| Cross-section one-sided suffix | `[0, P, 0, N, S, 0]` in `Sld_Xsections.xsec_geom` |
| Row terminators        | `e1 e3`, `e1 f2 e3`, `e1 f5 05 f6 e3`, or `e1 f5 05 f6 f2 e3` |

A terminator byte sequence inside a row's parameter body does not end that row
when the following bytes do not start a valid positional prefix and a later
terminator completes the row. A row whose next field is a named-record header
`e0 00` may end with `e1 f5 05 f6` without the final `e3`; the named-record
header bounds that row.

The curve namespace ends at the next `crv_array`, `lo_array`, `qlt_array`, or
`srf_array` label. The final positional row may use that next-array boundary
when its prefix and complete topology suffix are present but no row terminator
precedes the boundary. A segment without a complete prefix and suffix is not a
curve row.

The positional row's `feat_id` is the identifier of the modeling feature that
generated the curve. Surface-row and curve-row generator identifiers belong to
the same feature namespace. A nonzero generator identifier establishes that
feature identity even when no operation-state or feature-definition row is
stored for it.

The `crv_id` is a source reference and is not an occurrence identity. Within
one curve namespace, a native parameter, topology, or cross-section curve-row
record uses its family key with `<crv_id>` when that identifier occurs once.
When it occurs more than once, the native key is `<crv_id>-<source_offset>`
with the source offset rendered as a 20-digit zero-padded decimal value. The
repeated-row key does not alter any geometry or topology join: a semantic join
still requires one uniquely identified row.

When the byte following either row terminator begins a valid positional prefix,
that boundary prefix is authoritative; prefix-like byte sequences inside its
bounded parameter body do not introduce competing row starts. A segment that
contains a named preamble instead uses its unique valid prefix before the
terminal topology suffix.

A DEPDB cross-section curve count includes one labeled prototype followed by
`count - 1` positional rows. Each positional row has one fixed prefix and one
uniquely bounded six-reference `[0, P, 0, N, S, 0]` suffix. The bytes between them are the row's
parameter body. The final positional row can end at the `e1` immediately
before the next `e0` named-record header. A final
`e1 f4 04` occupies the last three bytes of the physical `Xsections` payload,
following the fifteenth positional row of a count-16 array. This section-end
form does not admit an interior `e1 f4 04` image or other `f4` operands as row
boundaries. These one-sided rows remain in the cross-section namespace and
do not define model half-edge topology. The prefix and six-reference tail
do not establish the internal numeric field grammar of the parameter body.
Retain that entire bounded body as opaque bytes until its producer and field
boundaries are established; do not scan past unknown bytes to promote interior
images as scalar values or references.

In `Sld_Xsections.xsec_geom`, the six fields are
`crv_hdr_geom_ptr[0]`, `crv_hdr_geom_ptr[1]`, `next_crv_hdr_ptr[0]`,
`next_crv_hdr_ptr[1]`, `ref_geom[0]`, and `ref_geom[1]`. `P` identifies the
section plane, `N` identifies the successor curve around that plane's
contour, and `S` identifies the reference surface that supplies the section
curve. Each reference requires a unique target in the same cross-section
namespace and generator-feature scope. The absent opposite side has zero
surface and successor references. The second reference-geometry slot is zero.
These are canonical reference identifiers. The three zero fields each occupy
one byte; each other field occupies one or two bytes. The complete tail is
six to nine bytes. `N` defines section-contour cycles when the successors form
a permutation. A feature can contain multiple cycles. Section-contour
incidence does not supply final-solid vertex, face, or edge identities.

In model topology, `F0` and `F1` reference faces in the `srf_array` namespace. `E0` and `E1`
reference the next edge for the two half-edge sides. When `previous(h)` is
unique, the equivalence relation `h ~ twin(previous(h))` defines topological
vertex orbits. The relation is symmetric and transitive; source identifier
order does not partition an orbit. The suffix graph defines half-edges, loops,
coedges, shells, and vertex orbits when both sides are present. `crv_pnt_dir` is
a per-side orientation-flag array, not a tangent vector. For pcurve endpoint
pairs, `01` traverses endpoint A to endpoint B and `f6` traverses endpoint B to
endpoint A. The two half-edge sides store complementary flags.

The closed successor loops of a face are its boundary. `VisibGeom` retains curve
rows beside those loops: a retained row can name the face from a side with a
null successor, a successor on another face, or a successor chain that reaches
an absent row. Such a side is outside every closed loop of the face and does
not bound it.

A closed two-edge loop between a cylinder row and a plane row is a ruling slit
when both edges name the same two rows and their two distinct ends lie on one
cylinder ruling. The plane contains both ends, so it contains that ruling, and
both edges are the same segment of it. The loop runs out and back, encloses no
area, and does not bound the cylinder face. A stored path of either edge on
the cylinder must keep one `u` and change `v`. A stored contour of the face
that names either edge prevents this reading. The other loops of the face bound
it. The two curves stay native, outside the body, and the face charges
`creo/topology.ruling-slit-native`.

A face with no loop on a plane, cylinder, or cone is stated partial
(`creo/topology.face-boundary-unstated`).

The two half-edge sides of one curve have opposite endpoint order. Their start
vertices therefore define the curve's oriented endpoint pair when either
side's closed loop supplies an end vertex. If both sides supply end vertices,
each must equal the opposite side's start vertex. A missing successor on one
face does not erase the endpoint relation proved by the other closed face.

The native successor order traverses an outer face boundary clockwise about
the orientation-adjusted surface normal. Surface-row `orient = 01` preserves
the stored normal and `orient = f6` negates it. Successor direction and
surface-row orientation are independent fields.

Every edge represented in a topological vertex orbit contributes both of its
non-null face carriers to that vertex. The orbit stores outgoing half-edges;
carrier incidence is not limited to the stored side of each edge.

The six-reference curve suffix stores face, successor-edge, and referenced
geometry identities. It does not store a vertex identifier or an XYZ tuple.
Its vertex identity is the equivalence class of incident oriented sides.
Sorting those sides and numbering their connected orbit components defines a
derived label, not a native persistent reference. Sketch `vert_tab.vertex_id`
instead belongs to the trim-vertex namespace joined by
`ent_tab.start_vtx`, `end_vtx`, and `center_vtx`.

The raw `type_byte` does not by itself identify a curve family.

The parameter body is the byte range after the two direction flags and before
the six-reference suffix. `F0`, `F1`, `E0`, and `E1` use the canonical
reference-identifier lane, extended with the packed `c0..df XX YY` tier for
values at least `0x4000`; the positional row header uses the same three-tier
lane for `crv_id` and `feat_id`. `R0` and `R1` replay the named prototype fields
`ref_geom[0]` and `ref_geom[1]` through the generic compact-integer lane, which
likewise accepts the packed tier for values at least `0x4000`. The
common `R0 = R1 = 0` form is the exact tail `00 00 e3`; nonzero reference
geometry values replace the corresponding zero compact integer, and the
null token `f6` replaces it when the row states no reference. These fields
are references, not curve parameters.

After `e3`, a row can carry array-item linkage before its row terminator. The
linkage consists, in order, of an optional `f7 <compact-link>`, an optional
`f8 <count> <count compact-links>` where `<count>` is a standard §2.1 compact
integer, and zero through four terminal compact links. A `<compact-link>` is a
§2.1 compact integer, the packed `c0..df XX YY` form (3 bytes), the extended
`ea XX YY ZZ` form (4 bytes), or the extended `eb XX YY ZZ WW` form (5 bytes);
only its extent bounds the linkage and its value is not interpreted here. A
final row can then carry `e1 e0 00` or `e1 f5 05 f6 e0 00` before the next
namespace boundary. Array-item linkage does not extend the parameter body.

A link list has one terminal compact link after it. A row can leave out
`f8 <count>` and keep the list. The list then has the last count that an earlier
row of the same `crv_array` states, the named row included, and the row has
exactly `count + 1` compact links. Rows without a list do not change this count.
A row that does not frame from its own bytes makes the count unknown until a
later row states one. A frame with at most four
uncounted links has precedence over a frame with a repeated list, so a repeated
list applies only to a row that has no other frame. A row with more than four
uncounted links and any other number of them does not frame, and charges the
curve loss of its section.

A suffix candidate is a sequence of four canonical topology reference
identifiers (with the packed tier for values at least `0x4000`) followed by two
generic compact reference-geometry values that
reaches `e3`. A unique candidate is valid
without namespace qualification. When multiple candidates exist, retain only
candidates whose `F0` and `F1` are zero or identify rows in the enclosing
`srf_array`. A face identifier absent from that array may qualify when it occurs
as an `F0` or `F1` role in a uniquely delimited topology row in the same
namespace. The enclosing `srf_array` qualification has precedence: when it
selects exactly one candidate, namespace evidence cannot replace or invalidate
that candidate, except a next edge as stated below. Namespace evidence is a
fallback only when no candidate passes the enclosing `srf_array` qualification.
Exactly one candidate after the applicable qualification is valid. Zero or
multiple candidates withhold the complete row from typed parameter records. The
same rule frames the topology row. Its scalar walk retains each decoded token with body-relative offset,
length, and exact bytes.
Canonical `f7` entity references retain the same span data. Maximal bytes
claimed by neither class form opaque spans, so the three span sets partition
the complete body.

The next edge on each side goes around the same face, so its row can confirm the
face of that side. Here, the row of a next edge is the unique positional row with
its identifier in the same namespace. It contradicts a candidate if it does not
name the face on its side, or if the side has no face and the row has two. A
contradiction does not prove a wrong candidate: rows of a nonvisible namespace
have next edges on other faces. Another candidate replaces the valid one only if
all of these conditions are true:

- The row of a next edge contradicts the valid candidate.
- No complete parameter body ends at the start of the valid candidate.
- The other candidate has the same `E0` and `E1` and starts at an earlier byte.
- On each side where the faces of the two candidates are different, the row of the
  next edge names the face of the other candidate and not that of the valid one.
- On each side where they are the same, the row of the next edge names the face,
  or the side has no face.
- No other candidate with the same `E0` and `E1`, with an earlier or a later
  start, meets the two conditions for the sides.

Otherwise the valid candidate stays. After a replacement, these conditions apply
again to the rows whose next edge is the corrected row. Rows that all have the
same wrong reading of a face do not contradict one another and stay.

Each replacement is the most likely reading and not a proof, because only the
next edge on that side states the new face. `topology.curve-face-contradicted`
covers each row with a replacement. It also covers a contradicted row that keeps
its faces when another face is possible: its parameter body is not empty and not
complete, and on a contradicted side another candidate with the same `E0` and
`E1` has another face. If that candidate starts later, the row of the next edge
must also name its face. All visible rows give one loss and all nonvisible rows
give one. Each names the first eight rows and counts the others.

### 4.1 Pcurve endpoints

A plane envelope defines domain bounds and model-space corners. The plane
parameter chart comes from its complete local system. An unresolved local
system leaves the parameter chart unresolved, including when the envelope
establishes a geometric plane.

A direct curve body consisting of exactly eight scalar slots and no references
has the layout below. In its stateful scalar language, `18` is zero, `12` is
positive pi/2, `0f` is positive one, `10` is negative one, and `0e` is
positive one half. A token-boundary `0d` is positive one quarter and replaces
the value inherited by subsequent repeats. `e4`, `e5`, and `e6` repeat the
preceding scalar one, two, and three times. `e7 <count>` repeats it a positive compact-integer
number of times. The count occupies no scalar slot.
The first value is a literal; no value is inherited from another record.
A repeat cannot exceed the remaining slots. Explicit coordinates use the signed
first-coordinate lane, including positive eight-byte `2d`, negative eight-byte
`46`, and the positive DICT exponent lattice. Every literal replaces the
preceding value. The complete bounded body supplies exactly eight finite values.

A named prototype `crv_pnt_arr f9 02 04` uses the same stateful eight-slot
scalar stream and endpoint order. Its complete eighth value ends at the owned
array boundary or the next `e0` named-field boundary. An `e0` inside an explicit
scalar payload is data. No partial slot or trailing scalar belongs to this
array.

A positional eight-slot endpoint body with a token-boundary `1a` literal or
`00 04 <low>` replacement uses the angular scalar stream in §4.1.1. A
complete standard stateful endpoint body has precedence. The angular body
contains exactly eight finite slots and consumes its complete boundary.
Its full-width literal openers are `19`, `28`, `2d`, `32`, and `46`.
The exact wrapper `d7 e8 03 <scalar> 1e` selects the held-scalar production at
a token boundary. It occupies one held scalar slot and retains the row-lane
literal grammar; wrapper bytes are not parameter values. A payload byte sequence
inside another scalar does not select this production. No unclaimed byte is
permitted in either complete production. The parameter row and its uniquely
identified topology row have the same raw `type_byte`; a same-identifier row
of another type does not bind the body.

| Slots  | Meaning                            |
| ------ | ---------------------------------- |
| `0..1` | Endpoint A in face `F0` parameters |
| `2..3` | Endpoint A in face `F1` parameters |
| `4..5` | Endpoint B in face `F0` parameters |
| `6..7` | Endpoint B in face `F1` parameters |

A bare terminal `18` supplies the final zero slot when seven preceding scalar
slots are present. A direct `crv_pnt_arr f9 02 04` body stores the same layout
and occurs once in its labeled prototype. Each of
`crv_hdr_geom_ptr[0]`, `crv_hdr_geom_ptr[1]`, `next_crv_hdr_ptr[0]`, and
`next_crv_hdr_ptr[1]` occurs once in the same prototype; repeated endpoint or
topology fields make the prototype ambiguous.

The named prototype's `crv_pnt_dir` array stores the two half-edge direction
flags. A unique named prototype topology record supplies a rowless edge when a
positional or prototype topology suffix references its `crv_id` as `E0` or
`E1`. That record forms a half-edge graph row when the prototype, its
topology record, its direction array, and both face references are unique in
the enclosing model namespace. The face-reference roster contains visible
and non-visible surface-row identifiers and the `geom_id` values of complete
active-datum cylinder rows with admitted carriers and unique identifiers.
The active-datum row binds its identifier to its feature owner and signed
carrier frame. A named prototype that is not
referenced as a successor remains schema data.

### 4.1.1 Legacy ASCII curve topology and endpoints

In legacy ASCII persistence, the model curve namespace is the unique complete
`crv_array` object array directly below the unique
`Sld_VisGeom.active_geom` object. Each direct element is one `crv_array` curve
object. A curve object is a complete topology row only when it has one scalar
`crv_id`, `type`, and `feat_id`, one dimension-`[2]` type-1 `crv_pnt_dir`
array, and one scalar field for each of
`crv_hdr_geom_ptr[0]`, `crv_hdr_geom_ptr[1]`, `next_crv_hdr_ptr[0]`, and
`next_crv_hdr_ptr[1]`. The two `crv_hdr_geom_ptr` values are the `F0` and `F1`
surface identifiers. The two `next_crv_hdr_ptr` values are the `E0` and `E1`
successor curve identifiers. A missing, duplicate, dimension-incomplete, or
non-signed direction field withholds the typed row.

The legacy `crv_pnt_dir` values `1` and `-1` encode the `01` and `f6`
endpoint directions respectively. A complete `crv_pnt_arr` type-2 array has
dimensions `[N, 4]` with `N >= 2` and exactly `4N` finite values in row-major
order. Each sample row stores the two adjacent face-chart coordinates. All
rows together are the ordered, pointwise-corresponding samples of a complete
two-chart path, as in the binary canonical two-chart body. The
first row is endpoint A and the last row is endpoint B:

| Slots | Meaning |
| ----- | ------- |
| `0..1` | Endpoint in face `F0` parameter space |
| `2..3` | Endpoint in face `F1` parameter space |

Intermediate rows are samples between the endpoints. Where they exist, the chord
between the endpoints is not the path. The path binds to the same `F0`/`F1`
faces as the topology row. In the chart of a cone whose stored half angle is
negative, `u` and `v` of each sample change sign in the same way as at an
endpoint. The array stores complete double-precision values. A path whose
endpoints do not agree in the two charts within `1e-7` of their coordinate scale
gives no endpoint witness. A complete legacy curve namespace uses the same
half-edge successor, vertex-orbit, face-loop, and carrier admission rules as the
binary `crv_array` namespace.

The angular literal tokens in an endpoint chart are `11` positive pi,
`12` positive pi/2, `13` positive 2*pi, `14` positive 3*pi/2, `15` negative
pi, and `16` negative pi/2. The form `00 <literal> <low-byte>` replaces the
last byte of that literal's big-endian IEEE-754 image. Its literal selector
also admits `0e` positive one half, `0f` positive one, and `10` negative one.
A complete eight-slot endpoint body with a token-boundary `19 <tail7>`
also admits the floating `19`, `32`, `1b`, and `34` coordinate forms in
§3.4. The first scalar is explicit, and repeats remain bounded by eight slots.
The same endpoint production occupies a complete counted two-row chart body.

A binary canonical two-chart body opens `fc <count>`, where `<count>` is a
compact integer of at least two. Exactly `count` sample rows follow. Each row
contains four finite scalars in this order:

| Slots  | Meaning                                  |
| ------ | ---------------------------------------- |
| `0..1` | Sample coordinates in face `F0`'s chart |
| `2..3` | Sample coordinates in face `F1`'s chart |

The first and last rows are the edge endpoints. Intermediate rows are ordered,
pointwise-corresponding pcurve samples. A later row in the same `crv_array`
namespace with the same nonzero `feat_id` and raw `type_byte` replays the unique
canonical sample count without the `fc <count>` prefix. The canonical or
replay body is complete only when exactly `4 * count` scalar slots consume its
bounded parameter body. It has no trailing parameter-bound scalars. Exactly one canonical count for the feature and raw type must complete the
unprefixed replay body.

When a complete row admits competing topology-suffix starts, a unique complete
counted body fixes the suffix start before any preference for materialized
face identifiers. The suffix retains its complete compact references even
when their surface owners are not admitted. A materialized identifier that
matches only a reference's low byte does not change that boundary. Multiple
complete counted-body suffix readings leave the boundary unresolved.

A compact reference of two bytes can also give a second suffix start at its low
byte. When face identifiers do not select a start, a row of raw type `00`,
`01`, `06`, or `08` takes the unique start whose preceding body is a complete
eight-slot endpoint frame or two or more complete four-column samples. Each
scalar and bounded repeat must consume the body through its final byte.
This boundary does not require materialized surface rows. Zero or multiple
complete starts leave the boundary unresolved. A body extent establishes the
suffix boundary; its surface charts and stored path still control geometry
admission and arc interval selection.

For raw curve type `08`, a complete named `crv_pnt_arr f9 <rows> 04`
matrix or a complete `fc <rows>` matrix declares a four-column extent.
Its replay scope consists of the physical `crv_array`, nonzero `feat_id`,
raw curve type, and terminal parameter-class identifier. A declared shape
can bound a subsequent bare matrix only within that scope. An incomplete
redeclaration does not supply a replay extent. The bounded
scalar-image forms are `18` (one byte), `28`, `2d`, `41`, and `46`
(eight bytes), and `4b..df` (seven bytes). Exactly `4 * rows` complete
images end at the first of the six compact topology references. A unique
complete matrix boundary precedes a face-identifier preference, including a
preference that matches only the low byte of a reference. Matrix extent and
parameter-class identity do not assign numeric signs or chart coordinates.

Each chart sample at one index describes the same spatial point. All sample
indices belong to the stored curve. For two-chart paths, chart agreement,
endpoint evidence, and vertex-domain agreement use a `1e-5` relative
tolerance on the largest coordinate to accommodate stored sample rounding.

The pcurve and cylinder-rotation scalar streams define `11` as positive pi
and `13` as positive two pi; pcurve and revolution-endpoint streams also read
the signed and quarter-turn angular constants `14` (`3*pi/2`), `15` (`-pi`),
`16` (`-pi/2`), and `17` (`-2*pi`), along with `00 K B` for those angular
selectors. Two-chart constant replacement (`00..=02 K <low>`) also reads `17`
(`-2*pi`). The pcurve, two-chart, and cylinder-rotation
scalar streams also read the nine-byte section full-width scalar `ed <tail8>`
as a big-endian binary64 value; pcurve streams also read the eight-byte
zero-padded scalar `ec <tail7>` and DICT prefix `a4 <tail6>` mapped to IEEE
high bytes `bf c0`. The opener is not part of the IEEE word and a
non-finite value is refused. The three-byte form `00 K B`, with
`K` in `03`, `0c`, `0d`, `0e`, `0f`, `10`, `11`, `12`, `13`, `14`, `15`, `16`,
or `17`, replaces the low IEEE-754 byte of the corresponding constant with `B`.
Those constants are positive one eighth, positive one tenth, positive one
quarter, positive one half, positive one, negative one, positive pi, positive
pi/2, positive two pi, `3*pi/2`, `-pi`, `-pi/2`, and `-2*pi`. The three-byte
scalar `1b X Y` reconstructs IEEE-754 bytes
`3c X Y 00 00 00 00 00`; `34 X Y` reconstructs
`bc X Y 00 00 00 00 00`. A bare `04` token is the largest double below one
in the angular, legacy two-chart, revolution-endpoint, and pcurve streams. A
bare `0d` token is positive one quarter in the stateful plane,
cylinder-rotation, endpoint-pcurve, and two-chart streams.
These forms occupy one scalar slot and replace the preceding value used by
subsequent repeats. Cylinder-rotation repeats
use `e4`, `e5`, and `e6`; pcurve streams also admit the counted `e7` form.

The scalar stream uses the direct eight-slot pcurve literals and bounded
repeats, including `12` positive pi/2 and `e7 <count>`. The first scalar is
a literal. A counted body also reads constant-replacement heads `00..=02`
with selector `03` (one eighth), `04` (largest double below one), `0c` (one
tenth), `0d`, `0e`, `0f`, `10`, `11..=17` (angular literals), or `18` (zero) and
`n + 1` low-byte replacements, the five-byte zero-padded big-endian binary64
prefix `eb <b0..b3>` (finite values only), and
the grouped lattice prefixes `19..=4a` of §9.1 (forms 0, 1, 2, and 4 as listed;
form 3 as the four-byte `lead x y z 00 00 00 00` image). Prefix
`a4 <tail6>` maps to the IEEE high bytes `bf c0`. In complete direct, replay,
and counted pcurve bodies, explicit `2d` is positive and explicit `46` is
negative in both chart-coordinate slots. A counted body may be followed by the
seven-byte enclosing-row trailer `c0 xx yy c0 zz ww c0`; the `4N` scalar frame
ends before that trailer and the trailer supplies no scalar slot.
The other explicit coordinates use the signed first-coordinate lane, except
that in the legacy two-chart production a second-coordinate
`4f <tail6>`, `50 <tail6>`, or `57 <tail6>` reconstructs `3f c1 <tail6>`,
`3f c2 <tail6>`, or `3f ca <tail6>`. Seven-byte DICT prefixes `4b..df` except
`a4` use the DICT table of §2.3 in these scalar streams; a legacy two-chart production's
`53 <tail6>` in the first chart's first coordinate reconstructs
`3f c5 <tail6>`. In the angular stream, these bodies, and the legacy and
angular two-chart productions, `41 <tail7>` gives `bf <tail7>`, and
`58 <tail6>`, `59 <tail6>`, and `5a <tail6>` give `3f cc <tail6>`,
`3f cd <tail6>`, and `3f cf <tail6>` in every chart-coordinate slot. A two-row
body that contains a `19 <tail7>` scalar uses the same four forms.
A repeat carries across chart and sample boundaries but cannot exceed
`4 * count` slots. In the legacy two-chart production, either chart's first
coordinate slot defines `32 <tail7>`
as an additional eight-byte negative sub-unit scalar that reconstructs
IEEE-754 bytes `bc <tail7>`, as in the angular stream. An `fc 05` body whose
byte after the prefix is `46` or `2d` admits the cap-circle point production.
The same bounded bytes also admit a five-row two-chart reading when the
complete counted scalar grammar consumes twenty slots. The face charts and
edge endpoints select that reading: the mapped charts agree pointwise,
each mapped point lies on the edge carrier at stored-sample tolerance, and
the first and last samples match the edge endpoints. A scalar opener alone
assigns no chart or cap placement. An `fc 05` body whose byte after the
prefix is another scalar token is a counted five-sample two-chart body. The chart pair
for a spline face is the interpolation surface's `(u, v)` pair. A plane uses
its stored affine `(u, v)` frame. An extrusion uses profile parameter followed
by sweep coordinate. Other surface families use their stored surface chart.

An angular two-chart scalar stream contains at least one standalone angle
literal from `11 = pi`, `13 = 2*pi`, `14 = 3*pi/2`, `15 = -pi`, or `16 = -pi/2`,
or an `ec` or `ee` token, at a token boundary. `12` retains its positive pi/2 value. The stream uses the
bounded preceding-scalar repeats and signed first-coordinate explicit values.
Its tiny forms reconstruct IEEE-754 bytes as follows: `19 <tail7>` gives `3c
<tail7>`, `32 <tail7>` gives `bc <tail7>`, `1a B C` gives `3c B C C C C C C`,
`33 B C` gives `bc B C C C C C C`, and `1b B C` gives
`3c B C 00 00 00 00 00`. The seven-byte form `1d <tail6>` gives
`3c <tail6> 00`; the eight-byte form `1e <tail7>` gives `3d <tail7>`. The
four-byte form `ea B0 B1 B2` gives `B0 B1 B2 00 00 00 00 00`, as in the frame-slot
lane (§9.1). The legacy two-chart and pcurve stateful streams also read this
four-byte form. The angular stream also reads the eight-byte form `ec <tail7>`
as `<tail7> 00` and the four-byte form `ee B0 B1 B2` with `B2` in `{99, ff}` as
`B0 B1 B2 B2 B2 B2 B2 B2`; either token marks a counted two-chart frame as
angular even when its only standalone angle literal is `12`. Each occupies one
scalar slot. The form `00 <literal> <low>`
replaces the literal's low IEEE byte with `low`; the literal is an angle or one
of `04`, `0e`, `0f`, `10`, and `18`. For this replacement, `04` has IEEE image
`3f ef ff ff ff ff ff ff`. The replacement supplies the value used by following
repeats. A two-row counted or count-bound replay body that completes the floating
eight-slot endpoint production uses that production. A frame with an
additional angle literal uses the angular production when it consumes the
complete scalar body with the exact declared sample extent; other frames that
complete the legacy two-chart production use that production. These conditions
select the scalar production for every sample in the frame.

A curve with raw type `01` and owner class `911` Hole defines an axial
boundary line from one complete direct eight-slot chart frame or a counted
two-row chart frame. Both incident cylinders have the same owner, equal
radii, parallel axes, and one axis line. Each owned source envelope passes
the bounded rotation placement gate. Each angular interval is shorter than
one turn. Both endpoint paths lie within their axial and angular bounds.
Each path's full unwrapped angular travel stays within the angular
agreement tolerance, and its arc travel stays within the positional
agreement tolerance. The endpoints select one angular
boundary in each cylinder. The two boundaries have opposing inward radial
tangents and define the same generator line. Both chart paths align with the
solved edge endpoints. The stored boundaries define the line carrier.

A curve with raw type `00` and owner class `911` Hole defines a directed
circular interval from one complete paired sample record with at least three
samples.
The record's incident face pair equals the curve row's incident pair. One
face is a plane and the other is a cylinder. The cylinder has one same-owner
bounded carrier in its selected visible or active-datum namespace. Each
visible plane local system with either face identifier has a complete frame.
Both chart images agree at every sample. The analytic circle lies on both
surfaces and contains every mapped point. The first and last samples align
with the solved edge endpoints. The interior samples advance strictly inside
exactly one directed circular interval. That interval supplies the edge's
oriented circle and parameter range. The cap pcurve is the circle's complete
projection through the admitted plane chart.

A type-two named `crv_pnt_arr f9 <count> 04` stores the angular or legacy
two-chart stream in `count` four-scalar rows, with `count >= 2`. Its bounded
body ends at the following type-one `crv_hdr_geom_ptr[0]` field. Its unique
prototype topology supplies both face identifiers. The first and final rows
give the endpoints; all intermediate rows retain their corresponding chart
samples. The array count, both face references, complete field boundary, and
angular or legacy scalar production must all be defined. When the legacy
fallback decodes a named array that contains no angular token, the record is
not marked as angular.

The angular chart construction uses two independently defined, complete
incident-face frames for its model-space constraints. Every corresponding model-space point is finite, and the two
images agree through the complete path. The unique native curve-topology row
binds the first and final points to the two half-edge start vertices. Direction
bytes `01 f6` preserve endpoint order; `f6 01` reverse it. Each directed
endpoint satisfies every admitted analytic carrier incident to its vertex
orbit.

Every available face chart is evaluated at every sample. When both face
surfaces are available, corresponding model-space points must agree. In the legacy production, a missing face surface leaves a complete path
in the available face chart; that path supplies one-sided, non-authoritative
endpoint evidence. An angular-selected frame whose legacy production decodes
identical scalar slots retains that one-sided endpoint evidence when angular
chart admission fails; its model constraints remain withheld. An
angular-selected frame whose other stored face reference is zero likewise
retains the complete path in its one available face chart as one-sided,
non-authoritative endpoint evidence, with its model constraints withheld. Two agreeing
complete paths supply authoritative endpoint evidence. A nonperiodic spline
sample marginally outside its stored parameter interval is evaluated with the
polynomial of the adjacent boundary knot span. It is not clamped or rejected.

### 4.1.2 Pcurve operand join

An endpoint path in one face parameter space maps to model space through that
face's stored surface chart. The path is a boundary witness only when its
mapped points satisfy both placed incident surface carriers. For two plane
carriers, their normals must be nonparallel so that the operand join has one
intersection line. A complete linear path uses its two endpoints and the
interpolated points between them for this carrier test. A counted chart path
whose intermediate rows leave the straight carrier of its own chart supports
the carrier that another path of the same curve defines when every mapped row
lies on that carrier.

One face path can establish a one-sided endpoint witness when the other face
path is incomplete or fails the carrier join. A failed path does not veto a
different path that has a complete carrier proof. Every carrier-proven path
for one curve must agree on the ordered model-space endpoint pair. A path that
conflicts with an already solved endpoint vertex is not evidence. When the
incident carriers do not provide a unique supported join, retain the complete
face paths and require their mapped endpoint pairs to agree. Positional
endpoint paths and analytic vertex-domain intersections agree at the stored
positional sample precision of `1e-7` relative. In the analytic vertex solver,
the fixed-point candidate and endpoint-ambiguity gates compare stored chart
samples and use the `1e-5` relative tolerance of those samples (§4.2). The
analytic-candidate dedupe gate keeps the strict `1e-9` relative comparison, and
the fixed-endpoint conflict gate uses `1e-7` relative.

### 4.2 `fc` curve bodies

An `fc` prefix is resolved by exact body grammar. A complete two-chart body
uses the byte after `fc` as its sample count. Other complete forms use it as a
body-family subtype. A partial token match does not select either meaning.

For `fc 02`, the counted production is a two-row, two-chart array. Its eight
scalar slots have this order:

| Slots | Meaning |
| ----- | ------- |
| `0..1` | Endpoint A in face `F0`'s chart |
| `2..3` | Endpoint A in face `F1`'s chart |
| `4..5` | Endpoint B in face `F0`'s chart |
| `6..7` | Endpoint B in face `F1`'s chart |

The complete short production below supplies one face path. The complete
counted production supplies two face paths. A zero face reference does not
shift either chart's slots. A reference operand, undefined scalar, unread
byte, truncated scalar, or nonunique complete parse prevents the counted
production from supplying endpoints.

| Subtype | Body family                             |
| ------- | --------------------------------------- |
| `fc 02` | Short pcurve-style endpoint record      |
| `fc 05` | Cap-circle point record or counted five-sample body |
| `fc 13` | Four-role parameter and coordinate path |

The complete short `fc 02` endpoint body has the form
`fc 02 | u0 | v0 | 0 | 1 | u1 | v1 | 2 | T`, where each `u`/`v` slot is a
finite scalar. The literal marker byte images are `18`, `e4`, and `29 ff ff`
for `0`, `1`, and `2`, respectively; the last image decodes as the largest
binary64 value below `2`. `T` is a three-byte terminal operand whose first
byte is `34`. The `u`/`v` pairs are endpoint A and B in the first topology
face's stored parameter chart. The terminal operand remains opaque. The
second topology face supplies the carrier join; it does not supply a second
parameter path. A decoder may transfer this path only after mapping both
endpoints through the first face chart and applying the ordinary endpoint and
carrier admission rules.

`fc 05` records store cap-circle control points in the order `A`, `B`, `t`, `C`, where `A` and `C` use eight-byte world-coordinate tokens and `B` and `t` use DICT or standalone-zero scalar tokens. `C` is the owning cylinder's row-frame axial ordinate; the paired cap planes provide its model-space axial coordinate. `t` is the angular curve parameter in radians. The signed relation between successive polar angles and `t` determines curve sense and the parameter-zero radial direction; it does not select the cylinder's axial direction when the paired-cap span witness is complete. For a model-X axis, `(A, B, C)` maps to `(Z, Y, X)`; for a model-Y axis it maps to `(X, Z, Y)`; for a model-Z axis it maps to `(Y, X, Z)`. The row-frame radial vector `(A, B)` maps to `(0, B, A)`, `(A, 0, B)`, or `(B, A, 0)`, respectively.

A complete four-role `fc 13` path associates a curve parameter `t` with
three coordinate roles `A`, `B`, and `C`. In a circular chart, `A` and `B`
are transverse ordinates, `C` is the held axial ordinate, and `t` is angular.
The point-first phase stores `[A_i, B_i, t_i, C_i]`. The parameter-first
phase stores `[t_i, C_i, A_i, B_i]`.

If a retained scalar walk starts after `t_0`, its four-field physical groups
are `[C_i, A_i, B_i, t_(i+1)]`. The final `[C_n, A_n, B_n]` completes the
sample whose parameter precedes it. It is not a trailer. The sample count
includes this terminal sample. Normalize the complete role cycle before
pairing parameters with coordinate values.

In a complete owned parameter position, `20 10 00` encodes zero and consumes
one parameter slot. It does not separate a terminal point from its path.
An undefined parameter or coordinate image retains its bounded role and raw
bytes; it does not remove the terminal sample or supply an invented value.
These role and terminal rules do not define a spatial control polyline,
NURBS control poles, signed chart branches, or a model-space placement.
A model-space carrier requires a complete native chart and independent
endpoint and carrier invariants.

In an `fc 14` body for a circle shared by an axis-aligned coaxial circular cone
and cylinder, every `2d` world-coordinate token is the same exact token image.
Its value is the circle center's coordinate on the common axis. The value
selects one of the two algebraic cone-cylinder intersection circles only when
exactly one candidate has that axial coordinate.

An `fc 05` cap-circle body consists of complete four-scalar point groups after
the `fc 05` prefix followed by the single-byte `ff` body terminator. A body
without the terminator can end immediately after the final group. Other
unclaimed trailing bytes invalidate the analytic circle carrier.

An unrecognized parameter token inside an otherwise complete point group does
not alter the point coordinates or held ordinate. The following eight-byte
world-coordinate opener bounds that token within at most eight bytes. Such a
record can establish its exact center and radius from the point equation, but
does not establish parameter sense or the parameter-zero radial direction.

Recognized eight-byte `46` and `2d` world-coordinate tokens in an `fc` body
retain their decoded millimeter value, exact bytes, body-relative offset, and
token length. Bytes between recognized tokens remain owned by the enclosing
curve parameter body as maximal opaque spans. The coordinate-token and opaque
span sets partition the complete retained body. Scalar order does not assign
point or parameter roles.

Within the complete `fc 05` point-group scalar lane, the positive DICT prefixes
`70`, `71`, `74`, `76`, `80`, `81`, `8b`, `90`, `91`, `a1`, `a2`, `a3`, and `b7` each consume six payload bytes
and reconstruct the two high IEEE-754 bytes from the prefix. In particular,
`8b <tail6>` reconstructs `40 00 <tail6>` and `71 <tail6>` reconstructs `3f e6
<tail6>`. These lane-specific interpretations take precedence over wider
context-independent forms of the same prefix. Prefix `70` reconstructs
`3f e5 <tail6>` and prefix `80` reconstructs `3f f5 <tail6>`. A prefix outside
an admitted scalar slot does not establish a positive-DICT value.

An `fc 05` cap pair belongs to one cylinder when each curve suffix binds one
side to the same `geom_type = 24` face and the other side to a `geom_type = 22`
face. The records must have equal radii and equal in-plane centers at distinct
constant cap ordinates. This binding establishes the cylinder radius and its
axis line in the owning feature's row frame. Model-space placement additionally
requires that feature's row-frame transform.

When both cap-plane outlines establish parallel axis-normal planes, the paired
cap span supplies the axis direction and `v = 0` origin directly. The cap
offsets supply each circle's model-space axial coordinate through
`cap_origin_axis = origin_axis + axis_sign * cap_ordinate`.

Each participating `fc 05` curve is a circle centered at the shared in-plane
center and its own transformed cap ordinate, with the cylinder axis and radius.
The curve identifier remains the `crv_array.crv_id`.

One `fc 05` curve bound to one cylinder face and one resolved axis-normal cap
plane independently defines its model-space circle and the cylinder carrier.
The cap plane supplies the model-space axial coordinate. The paired-cap span
supplies the cylinder axis sense and native `v = 0` origin. The fitted center
and radius define the axis line and cylinder radius. When every stored
parameter agrees with one signed polar-angle progression, that sign defines
curve sense and the extrapolated parameter-zero radial direction defines the
circle and cylinder reference direction. Otherwise, the cap-plane normal
supplies a neutral axis sense and the radial direction from the fitted center
to the first stored sample supplies a neutral reference direction. The
cylinder axis passes through the cap-circle center. A neutral angular chart
changes neither carrier equation and does not assign native parameter
semantics.

## 5. Topology and section records

A planar face region can have a strictly convex polygon perimeter of typed line
edges and disjoint two-edge circular hole loops. Each circle loop has two
distinct circle carriers with one center, radius, and axis parallel to the
plane normal. Its closed native pcurve paths have diametrically opposite
endpoints. Every polygon edge places all other polygon vertices strictly on
its interior side. Every circle center lies farther than its radius from each
polygon edge, and every center pair is farther apart than the sum of their
radii. These conditions establish the polygon as the outer loop and each
circle as an inner loop.

The loops of a planar face also have one order when each two-edge loop is a
proved circle loop and each other loop maps through the placed plane chart to
a polygon of its solved start vertices with nonzero area. Exactly one polygon
strictly contains every other polygon and every circle disk. A polygon
strictly contains a disk when the circle center is inside the polygon and
farther than the radius from each polygon edge. The circle disks are pairwise
separate. The containing polygon is the outer loop and precedes the other
loops.

In a two-edge loop of one circle, when one edge has a proved semicircle range
and the other edge is an unbounded circle carrier with the same center, radius,
and parallel axis, the unbounded edge bounds the complementary semicircle. Its
interior point is the reflection of the proved edge's arc midpoint through the
common center. The unbounded edge's increasing parameter range in its own
oriented carrier is fixed by that interior point and its traversal endpoints.

On a plane, a two-edge loop of one bounded circle arc and one line chord is a
circular segment. The circle carrier has its center on the plane, an axis
parallel to the plane normal, and a parameter range span strictly between zero
and a full turn. The line carrier lies in the plane and contains both solved
endpoints. Solved boundary vertices lie on the plane, close in traversal order,
and match the projected circle range endpoints and line carrier. Native pcurve
endpoint paths, when present, agree with those endpoints. Sampling the arc
gives an inscribed polygon inside the segment; tangent lines at the arc samples
with the chord give a circumscribed polygon outside the segment. Containment of
a loop inside this segment uses the inscribed polygon. Containment of this
segment inside another loop uses the circumscribed polygon. A disjoint segment
loop is an outer region of its planar face.

Build the B-rep half-edge graph from the `crv_array` suffixes. A single-loop face has an outer boundary by topology. A two-edge loop is admissible only when its distinct edge carriers have typed non-linear geometry (circle, ellipse, parabola, hyperbola, or solved NURBS), or one bounded circle arc and one line chord meeting the planar circular-segment conditions, its boundary closes in traversal order from complete native pcurve endpoint paths, proved planar-cap parameter paths, or solved boundary vertices with analytic carrier geometry, and the resulting boundary is otherwise ordered by the same face rules. For multiple two-edge circular loops on a plane, two complete circle carriers with a common center and distinct radii provide the outer-to-inner order. Three or more such loops split by even depth, as full-circle loops do. A ruling slit (§4) is not a loop of its cylinder face. Other two-edge line-only loops, unbounded circle-line loops, and ambiguous circular loop sets remain native. Multi-loop faces otherwise require parameter-space containment to distinguish outer from inner loops. When a face loop's start-vertex polygon is degenerate, complete two-chart sample paths supply the chart polygons for the same containment test. When no placed surface chart is available, complete solved boundary vertices must prove one common plane before the same containment rule is applied. A complete two-chart sample path over any solved surface pair supplies a cubic NURBS intersection curve and both chart pcurves when the chart images agree at `2e-5` relative to the larger chart or model coordinate scale and the chart-mapped NURBS paths agree with the 3D curve at `1e-4`. In legacy ASCII persistence, a sample path on one placed surface supplies the same curve and the pcurve of that surface when the other face has no placed surface. With two placed surfaces in binary or ASCII persistence, two paths that part by more than `2e-5` also supply the curve when the parts and both path ends stay within the stated part accuracy; the edge tolerance is then the largest measured distance between the curve and its paths. A polar cylinder pcurve that crosses the negative chart branch uses the complete sampled chart pcurve instead. A stored chart path supplies the pcurve of an edge whose curve comes from another carrier only when both path ends lie within `0.01 mm` of the edge vertices on the face surface. A path that ends farther away stays out of the coedge, and the coedge takes the path that another carrier states, if there is one. A coedge that is left without a path charges `geometry.visibgeom-curve-untransferred` with the measured distance. The edge keeps its curve and its vertices. A periodic conic edge whose stored two-chart sample path contains an interior point selects the directed arc that contains that point; the carrier reverses its parameter when that arc starts at the end vertex, and an endpoint within the stored-sample tolerance of the arc end matches that end. A face whose loop polygons are simple and pairwise disjoint, with no containment between them and no crossings except shared endpoints, splits into one region per loop. A non-planar face whose simple parameter-domain loop polygons group into two or more disjoint outer regions with nested opposite-winding holes likewise splits by outer region. Along a periodic parameter axis a loop polygon states its position only up to whole periods, so each loop is first moved by whole periods into the loop that encloses it. Two outer loops must stay apart for every whole-period offset. A loop that lies inside a hole is an outer region of its own on a planar and on a curved face. On a planar face, a two-edge loop of distinct non-crossing bounded circular arcs forms a curved outer region, and a set of two or more disjoint or strictly nested full-circle loops splits into one region per even-depth outer circle with its immediately enclosed odd-depth inner circles as holes. A pair of simple loop polygons that shares a vertex is classified from the unshared vertices and edge midpoints of each loop against the other: the pair is containment when one loop's test points all lie inside the other, and disjoint only when they all lie outside. An edge whose exact undirected endpoints appear as an edge of the other polygon omits its midpoint from that test, so two disjoint regions sharing a complete boundary segment classify as disjoint while identical polygons, partial-edge overlaps, and flush nested holes remain rejected. For disjoint-region splitting, a two-edge loop whose native endpoints are valid and non-conservative expands through its typed curves and surface chart so a simple curved region (for example, two circular arcs or a circular arc and a solved NURBS curve) participates with the same simplicity and disjointness rules; a degenerate two-line loop or an unsampleable edge remains native. On a planar face whose loop polygons are simple and non-crossing, the loop with the largest absolute area fixes the outer winding; a same-winding loop enclosed by another same-winding loop is split into its own region only when an opposite-winding loop lies between them. Otherwise the existing loop ordering decides. Each opposite-winding loop belongs to the smallest containing same-winding loop. For a planar face a curved loop edge follows its stored two-chart samples; a line or an edge without samples uses its solved vertex chord. For a solved analytic surface without native pcurve paths or stored two-chart paths, each loop edge samples its solved curve carrier at 24 uniform parameter stations (a line uses its endpoints), maps each station to the surface chart at `1e-6` relative to the surface image, keeps each successive periodic-U station on the branch nearest the previous one, and uses the resulting polygons for the same containment and pairwise-disjoint region rules; a station off the surface or a non-simple polygon leaves the face native. Native body components follow connected components of nonzero face references. In a legacy ASCII layout, a component is eligible for neutral admission when it contains at least one face whose visible surface carrier, boundary loops, edge carriers, and solved vertices all pass the admission gates. Only those eligible faces and edges enter the neutral body; references in the same component that do not pass the gates remain native. A component with no eligible visible face remains native. Neutral shells follow connected components of admitted face topology through shared edges or vertices.

An ordered circular or elliptic chart path states one arc when its first
and last samples match the two distinct edge endpoints in exactly one
order, every sample lies on the conic at the linear stored-sample tolerance,
and each chart's interior samples advance along the same unique arc. At
least one interior sample clears both endpoints by the stored positional
tolerance divided by the smaller conic radius. Both admitted charts agree
at every sample. The linear tolerance is `1e-5` times the largest of unity,
the conic radii, and the sample coordinate magnitudes; it applies separately
to the distance from the conic plane and the radial residual in model units.

When exactly one chart has an admitted carrier, selection from that chart's
complete ordered path alone is an assumption
(`geometry.conic-interval-single-chart`). Two admitted charts that disagree
supply no such assumption. An open conic edge without a selected interval
retains its carrier, endpoints, and incident faces and charges one interval
loss that identifies the edge (`geometry.conic-interval-unresolved`, or the
existing refusal of its revolution interval or of its sample path).

The ASCII `Sld_BasicData` object and binary `BasBasData` section state the
accuracy of the stored geometry. The binary section begins with
`e0 00 Sld_BasBasData 00 e3`. Its unique named type-2 fields `rel_part_eps`
and `max_part_size` hold finite scalars; a scalar ends at the next named field.
Its unique type-1 `fixed_model_eps` value selects relative accuracy when zero.
The type-2 scalar `rel_part_eps` is the accuracy relative to the part size, and
the type-2 scalar `max_part_size` is that size in the source length unit. Their
product is the part accuracy when `max_part_size` is positive and the type-1
scalar `fixed_model_eps` is zero; ASCII persistence also permits an absent
flag. The images of one vertex in the
charts of its incident faces agree within the part accuracy, not within the
precision of the stored numbers. A carrier intersection does not place a vertex
that has an image farther than the part accuracy from the intersection. This
occurs where the carriers are tangent, because a small carrier error then moves
the intersection a large distance. A vertex that carrier intersections and exact
chart endpoints leave open takes the image that is nearest to all of its other
images when these conditions hold:

- The vertex has two or more images, and all of its images are pairwise within
  the part accuracy.
- The other end of each contributing path is within the part accuracy of its
  vertex when that vertex is solved.
- Each contributing path between two vertices separates the selected endpoint
  images by more than the sum of their measured endpoint spreads. Each spread
  is the largest distance from that selected image to its stored images.

The vertex tolerance is then the largest distance from the vertex to its
images. A line or an open spline edge whose vertices are off the curve, but
within the part accuracy of it, runs between the places on the curve that are
nearest to the vertices. A spline can continue past a vertex, so an end of the
spline that is within the part accuracy of the vertex is not by itself that
place. The tolerance of each such vertex includes its distance from the curve.
The intersection line of two planes stays the carrier of an edge when it passes
the vertices of that edge within the largest distance from such a vertex to its
images.

The direction bytes of a curve row state the direction of its stored paths.
With `01 f6`, the paths run from the start vertex of the first half-edge to the
start vertex of the second half-edge. With `f6 01`, they run in the opposite
direction. The ends of a path can match the two vertices of a short edge in
both orders within the part accuracy. The stored direction then selects the
order. Without one of these two values, the path stays unassigned.

A face can store two or more loops on one plane or cylinder. Each loop bounds a
separate region of the surface when these conditions hold:

- One stored path on the face represents each edge of each loop. The path ends
  within the part accuracy of the edge vertices.
- No loop makes a turn round the cylinder.
- The parameter extents of each pair of loops are apart by more than two times
  the part accuracy in at least one parameter. An angle is measured as an arc
  length on the cylinder.

A complete straight endpoint pcurve on a plane defines a model-space line
between its independently solved boundary vertices when both vertices satisfy
the plane equation. This construction uses the native pcurve's straightness
and the placed vertices; a native chart origin or reference direction is not
required. Coincident vertices and vertices off the plane leave the carrier
unresolved. Its exported pcurve uses the neutral plane chart.

A vertex whose own endpoint evidence contradicts itself stays open. That
contradiction does not remove the endpoint evidence of an adjacent vertex when
every stored image of the adjacent vertex agrees with its point within the part
accuracy, or within `1e-5` when the part states no accuracy.

A non-visible curve row joins the visible topology graph only when a same-face successor walk from a visible row side reaches a closed cycle that uses it. When a stored successor is absent, the non-visible curve's stored parameter endpoints in that face chart can supply the unique next row incident to the exit endpoint. Its curve, edge, and loop identities use the `NovisGeom` namespace, and it belongs to the component whose visible faces it closes.

A positive `Geomlists.n_bodies` states expected body cardinality. A null
`first_quilt_ptr` distinguishes the absence of a quilt root; a face-adjacency
component states connectivity. These facts do not independently assign shells
to material bodies.

A source-owned solid geometry root and its complete `next_geom_ptr` roster
can span several disconnected face components. Those components need not be
separate bodies. Legacy `frst_geom_ptr` and `first_quilt_ptr` have distinct
roles. In legacy ASCII persistence, when `Sld_GeomDepend.frst_geom_ptr` is
positive and its `next_geom_ptr` chain over unique visible `srf_array` rows
terminates at zero, that chain owns the solid body; complete `next_geom_ptr`
chains from active `Sld_VisGeom.active_geom.qlt_array` entries
(`data_type = 57`, `used_by_feat_id = -1`, positive `first_geom_ptr`) outside
that solid chain name quilt-owned faces. The null `used_by_feat_id` states that
no feature consumed the quilt, so the quilt is a sheet body of the model. A
quilt chain that shares no surface row with the solid chain or with another
quilt chain, and whose admitted face loops share no curve with a face outside
the quilt, transfers as one sheet body. Any other quilt stays native as a
non-body component. When `Sld_GeomDepend.frst_geom_ptr` is zero and
`Sld_GeomDepend.first_quilt_ptr` is positive, an acyclic
`quilt_id -> next_quilt_ptr` walk terminating at zero over unique active
`qlt_array` entries whose `next_geom_ptr` surface chains are non-empty and
pairwise disjoint assigns each quilt's surface rows to its own body
(`quilt_id`) and marks visible `srf_array` rows outside those chains as
unowned. A modern `body_array` row likewise separates `body_id` from its
`first_geom_ptr` material-geometry reference.

On a class-911 hole feature, a `type = 0` boundary curve between a plane and a
same-feature circular cylinder or circular cone resolves its oriented circle
parameter interval from its complete paired two-chart sample path when the
constant-parameter isoline circle lies on both incident surfaces, all paired
chart points agree within stored-sample tolerance, and the ordered samples
select one arc between the solved edge endpoints. Establish the complete root,
body identity, same-model scope, and material roster before joining shells.
A missing target, repeated identity, incomplete chain, or unresolved owner
leaves that membership unresolved; a count or the first component does not
supply it.

For the ND single-root assumptions above, owner grouping must succeed before
body topology transfers. The root supplies one expected solid; face-component
size supplies no ownership. In a component with no admitted face, the
body-owned surface rows can own its retained wires. Missing rows and known
quilt or null owners do not constrain those wires. Conflicting body owners
or a visible row with an unread owner keep that grouping unresolved. Admitted
faces continue to require their own resolved owners.

Within an independently owned material group, neutral shells follow admitted
face connectivity through shared edges or vertices. A connected admitted-face
shell whose faces all lack a visible surface row, so that every face is an
active-datum or non-visible carrier, is a non-body carrier shell: its faces and
loop-only curves remain native and its face identifiers are reported as
`topology.non-body-component`. Its retained curve rows do not open or extend
the closed material shell. Solved edges not used by
an admitted face loop remain wire topology. Components without admitted faces
or solved edges remain Native. Body cardinality and the independently proved
grouping must agree before neutral body/region ownership is assigned. A
component is solid when every curve used by its admitted face loops has both
native half-edge faces in the same component; a side outside every closed loop
still names its face in the source row.

An edge needs a certain vertex with a known position at each of its two ends. The
ends are the start vertices of the two sides. They are certain only when the next
edge of at least one side also states where that side ends, and each stated end
is the start of the other side. A visible curve row without two such vertices
keeps its curve and its source row and gives no edge.
`topology.edge-ends-unresolved` names each such row of the transferred components
once. It does not name a row whose edge is absent for another reason:

- The topology of the part is not transferred.
- The component of the row remains native.
- Each face of the row is admitted and has a quilt owner or a null owner.
- The row bounds only a shell of non-visible or active-datum carrier faces.
- The layout is legacy ASCII, and no face of the row is admitted.

In an ND layout, faces whose surface rows have a null owner are outside material
body boundaries. The remaining surface-row owners give the body grouping when
the selected count does not equal the admitted component count or a component
has no admitted face or solved edge. A component is owned by a body when each
of its admitted faces that is not an active-datum or non-visible-carrier
surface has one visible row
and every such row names that body; active-datum faces and faces carried only
by a non-visible surface row have no visible row and
do not constrain the owner. Such a carrier face remains in the body only when
its admitted loops connect it through a shared loop edge or vertex to a
body-owned face. A carrier face in no such loop-connected component remains
native, its exclusive loop curves stay out of the body, and its admitted face
identifier is reported as `topology.non-body-component`. A component whose faces
name a quilt or only non-visible or active-datum rows is a non-body component:
it remains native and its admitted face identifiers are reported as
`topology.non-body-component`. A face named by a complete `qlt_array` quilt
geometry chain is also a quilt-owned face unless its surface row has a row
owner naming a body: a body-owned face stays with its body, while a remaining
quilt-owned face stays native, its exclusive loop curves stay out of the body,
and its component is removed from the admitted component count before the
selected body count is chosen.
A component is unowned when none of its faces has a visible row and it is not a
non-body component; it is not a body, its references remain native, and its
admitted face identifiers are reported as `topology.unowned-component`. A
component whose admitted faces name only null owners remains native and is
reported as unowned. A component that mixes body-owned and non-body-owned
visible rows, or whose admitted face misses a visible row, leaves body ownership
unresolved. Owned components that name one body form that body. The grouping
requires at least one owning body, no more owning bodies than the selected
count, and an admitted face or solved edge in each body.

ND layouts share `var_arr`, `segtab`, `order_table`, `ent_tab`, and `vert_tab`, joined by `ext_id`.

`feat_outl_info.outline f9 02 03` stores six sequential feature-local scalar
slots. `post_roll_back` and `post_regen` records store the same six-slot body
after `e3 f7 <class> f5 96 92 <selector>`. Each slot is independently bounded
by its scalar encoding; an undefined prefix does not remove that slot. A named
record beginning before slot six terminates the body; the remaining slots are
absent and own no bytes.

| Table         | Semantics                                                                                                                                                                                                                                                                                                                                                                                 |
| ------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `var_arr`     | Solver-variable table keyed by `key`; `type=1` is point `u`, `type=2` is point `v`, and `type=3` is radius; `value` is solved, `guess` is the pre-solve estimate, and `known`, `homogeneity`, and `uvar_id` retain solver state.                                                                                                                                                          |
| `segtab`      | Two-dimensional segments; `type=2` is LINE, `type=3` is ARC, and `type=10` is CIRCLE. A line uses `f6` as its null `cntrid`; an arc and circle use a center `pointid`.                                                                                                                                                                                                                    |
| `order_table` | Generated-entity ordering table.                                                                                                                                                                                                                                                                                                                                                          |
| `ent_tab`     | Trimmed profile entity chain.                                                                                                                                                                                                                                                                                                                                                             |
| `vert_tab`    | Trim vertices and their two incident `segtab` entities.                                                                                                                                                                                                                                                                                                                                   |
| `eqtn_arr`    | Solver-equation table. The header is an optional `f2`, `f8 <declared_count>`, optional `f7 <entity_ref>`, `fb e2`; a named prototype follows and closes with `f1 f7 <class> e2`. Positional rows store solver `equation_id` and `function_id`, followed by either an explicit `f8 <argument_count>` or an uncounted argument body, then `f6` auxiliary data and an `e2` row terminator. The final row may terminate directly at the following `f2 f7` table separator; the separator is not part of the row.                                                                                                                                 |
| `relat_ptr`   | Counted sketch-constraint relations. The `f8` count is the number of rows. Zero is invalid. The first row precedes the schema close and the other rows follow it. An `e2` ends each row but the last one, which ends at the first byte that opens no row token. Each row stores `id`, `used`, three four-slot operand vectors `a`, `b`, `c`, then `sign`, dimension selector, and relation-type discriminator. |
| `skamp_ptr`   | Counted solver-incidence rows. Each row stores `id`, `type`, `flags`, `status`, and a counted ordered array of section-entity `ent_id`/`sense` pairs. The named prototype may close its one-item schema directly with the outer `f3 f7 <table-class> e2` trailer; instantiated rows retain the same item class and row delimiters.                                                                                                                                 |
| `triples_ptr` | Counted joins from relation and equation identifiers to `skamp_ptr` incidence identifiers. Each of the three fields independently admits the `f6` null sentinel.                                                                                                                                                                                                                          |

Within an `eqtn_arr` argument body, `e4` occupies one slot with value one,
`e5` occupies two slots with value zero, and `e6` occupies three slots with
value zero. In the explicit-count form, `f6` occupies one null argument slot
when it occurs before the counted slot total; the following `f6` is the
auxiliary field. In the uncounted form, the first `f6` terminates the argument
body and is the auxiliary field. The equation table ends before the following
`scale`, `scales`, or `guesses` named record. The declared count and decoded row
count are independent native values.

When a feature table declares more rows than the reader decodes, the reader
gives up the rows from the first row it does not decode as a
`feature-table-rows` part. The part runs to the next table label or decoded
row of the feature definition, or to the end of the definition, and retains
its bytes.

Within each `var_arr` row, `value` and `guess` are independent scalar lanes.
The unresolved forms `00 <tail2>` and `34 <tail2>` occupy three bytes;
`01 <tail3>` occupies four. Each lane retains its complete body and has no
inline scalar value. A complete, enabled section constraint graph can supply
a separate row-level resolved value. That result does not rewrite either
stored lane or assign a value to the independent guess lane. An unresolved
`34` body does not use the numeric short-float rule of prefix `2a`.

A section full-width scalar starts with `ed`, has an eight-byte payload at
byte offset 1, and occupies exactly nine bytes. The complete owning field
sets the boundary. For coordinate types `1` and `2`, the payload is a
big-endian IEEE-754 binary64 value. The opener is not part of the IEEE word.
Embedded field names and record-control byte values in the payload remain
data. A truncated image is incomplete. A non-finite coordinate remains
unresolved. Other variable types retain the complete full-width image as an
opaque scalar role. An opaque stored value cannot receive an
equation-derived replacement.
A duplicate typed key with an opaque stored value blocks scalar consensus.

The named prototype starts after `fb e2` and contains the ordered fields
`type`, `key`, `value`, `guess`, `known`, `homogeneity`, and `uvar_id`.
Each field starts with `e0`, its field-type byte, its name, and a null byte.
`type`, `key`, and the three state fields use complete compact integers.
The complete scalar images frame `value` and `guess`. The prototype closes
with `f1 f7` and its row-class reference after those fields. An empty
prototype closes at that position without named fields.

The named `guesses` array declares twice the `var_arr` row count in logical
scalar slots. The first half stores guess bodies and the second half stores
value bodies in row-ordinal order. In this array, `e4`, `e5`, and `e6` replay
the preceding scalar once, twice, and three times; `e7 <count>` replays it by
that positive compact count. A replay requires a preceding scalar and cannot
exceed the declared count. The next named record begins after the exact
logical slot count.

A type-10 circle row stores direction slots `[0, 0, 0]`, point slots
`[f6, 1]`, a non-null center identifier, zero arc-orientation and
vertical/horizontal slots, a non-null radius reference, and an `f6` secondary
radius reference.
A type-1 point row stores direction slots `[0, 0, 0]`, point slots `[f6, 1]`,
a non-null point identifier in the center field, zero arc-orientation and
vertical/horizontal slots, and `f6` in both radius-reference fields.

`relat_ptr.used` retains an opaque compact integer. It does not select activity,
relation operands, a dimension, an equation, or a formula entry. A unique
complete `triples_ptr` join from the relation identifier to a `skamp_ptr` row
supplies activity from that row's status low bit. A set low bit means active;
a clear low bit means inactive. An absent or ambiguous join leaves activity
unspecified, independently of `used`. The same join supplies the activity of a
section equation. Only a row that is stated inactive is left out of the section
solution; a row of unspecified activity takes part. A type-zero relation that is
stated inactive can complete an open coordinate only as the assumption in the
type-zero relation rule states.

The `skamp_ptr` and `triples_ptr` array headers retain their declared counts,
table-class references, and source offsets independently of the number of rows
whose bodies decode.
The `ent_tab` and `vert_tab` headers likewise retain their declared counts,
table-class references, and row-class references independently of validated
trim rows.

For a complete `eqtn_arr`, the declared count is one greater than the number of
replayed positional rows because the count includes the named prototype. A
non-null equation argument is a zero-based ordinal into the containing
`var_arr` row table. It is not a `uvar_id`, point key, relation identifier, or
dimension identifier. Function `2` has exactly two argument slots and asserts
equality of the two referenced scalar rows. When both rows have type `1` or
both rows have type `2`, the assertion equates the corresponding coordinate of
their point keys. Function `3` has exactly three argument slots. Its first two
rows have the same type, either `1` or `2`; its third row has type `0`. The
third row key is a zero-based ordinal into a complete `dimtab_ptr` row table.
For dimension types `1` through `5`, the type-0 scalar and the selected
dimension magnitude are equal non-negative millimetre values. For type four,
that magnitude is the full diameter, twice the stored radius scalar. The equation
asserts that the absolute difference of the first two coordinates equals that
magnitude. An inline type-0 scalar, or a value resolved for that row through a
scalar-equality component, must equal the selected dimension magnitude. The
full-width scalar is not an absent value to fill from the dimension. When a
function-2 row pairs one type-3 row with one type-0 row, the type-0 key is a
zero-based ordinal into a complete `dimtab_ptr` row of dimension type `3`.
The type-0 scalar, selected dimension value, and type-3 radius scalar are
equal positive millimetre values;
each scalar may be resolved through its scalar-equality component, and the
type-3 row key is the radius identity. A matching bare point key does not
join a coordinate row to that radius or dimension.
Function `0` has exactly six argument slots. The first two rows are the type-1 and
type-2 coordinates of a first point. The next two rows are the type-1 and type-2
coordinates of a second point. The fifth row has type `0` or `3` and is the
non-negative radial distance. The sixth row has type `4` or `6` and is an angle
in radians. The second point equals the first point plus the radial distance
multiplied by `[cos(angle), sin(angle)]`. A zero radial distance produces a zero
coordinate difference and does not constrain the angle. A missing radial
distance or angle is resolved only when the complete point coordinates determine
a unique value, and a stored value must agree with those coordinates before the
equation is transferred.
Function `6` has five argument slots. The first two rows are the type-1 and
type-2 coordinates of a first point. The next two rows are the type-1 and
type-2 coordinates of a distinct second point. The final row has type `3` and
is their positive Euclidean distance. A missing type-3 scalar is derived when
both points are complete; a stored scalar must agree with that distance. An
incomplete point pair or a non-positive or conflicting scalar leaves the
equation native.
Function `35` has nine argument slots. The first two rows are the type-1 and
type-2 coordinates of a target point. The next four rows are the type-1 and
type-2 coordinates of two distinct reference points. The seventh row has type
`4`; the final two rows have type `5` and resolved scalar value zero. The target
point lies on the infinite line through the two reference points. A complete line
equation is required before a missing target coordinate is solved.
Function `13` has three argument slots. The first two rows have the same
coordinate type `2` and identify distinct point keys. The final row has type
`7` and resolved scalar value zero. The equation asserts equality of the selected
ordinates. An incomplete auxiliary row, a nonzero resolved auxiliary value, a mixed
coordinate type, or an ambiguous point key leaves the equation native.
Function `5` has a direct scalar-equality form with two type-6 rows followed by
a type-5 selector row whose resolved scalar value is zero. The first two scalar
values are equal. A finite value on either type-6 row supplies a missing value on the
other row. Conflicting finite values, a missing selector, a nonzero resolved
selector, another type sequence, or an inactive solver incidence leaves this
form native.
Function `33` has nine argument slots. The first eight slots are four type-1 and
type-2 coordinate pairs. The first two pairs identify one endpoint pair and the
next two pairs identify the other. The final row has type `7` and resolved scalar
value zero. The equation asserts equality of the squared Euclidean lengths of
the two endpoint pairs. A missing coordinate is solved only when the resulting
quadratic has one finite root that satisfies the complete equation system; two
roots, no root, an incomplete auxiliary row, or an ambiguous point key leaves
the equation native.

Function `42` has three argument slots. The first two rows have the same
coordinate type, either `1` or `2`, and identify two point coordinates. The
third row has type `6`. The type-6 scalar equals the arithmetic mean of the two
selected coordinates. A missing coordinate is solved from a finite type-6
scalar and the other coordinate; a missing type-6 scalar is derived from two
finite coordinates. A stored scalar or coordinate that conflicts with the
equation leaves that row native.
Function `31` has four argument slots. The first two rows are the type-1 and
type-2 coordinates of one point key. The final two rows are distinct type-6
scalars and bind the point's `u` and `v` coordinates, respectively. A missing
coordinate is solved from its finite type-6 scalar, and a missing type-6 scalar
is derived from its finite bound coordinate. A conflicting stored value leaves
the equation native.
Function `43` has eight argument slots. The first four rows are the type-1 and
type-2 coordinates of two distinct point keys. The fifth and sixth rows have
type `4` or `5`; the seventh row has type `0`; and the final row has type `5`.
The type-0 row is a non-negative axis distance between the two points. Its
value equals the absolute difference of exactly one selected coordinate. A
missing type-0 scalar is derived only when exactly one coordinate difference is
non-zero. A stored scalar must agree with exactly one coordinate difference.
Non-zero resolved type-5 auxiliary values, ambiguous coordinate matches, and
incomplete point pairs leave the equation native.
Function `16` has a direct four-slot form with two type-4 angle rows, a type-0
result row, and a type-5 selector row. When the selector's resolved scalar value
is zero and the first angle is not less than the second, the type-0 result is the
non-negative first-minus-second angle difference in radians, bounded by π. A
missing result is derived from the two finite angles; a stored result must be finite,
non-negative, and equal to that difference. A missing selector, a reversed or
over-π difference, or a conflicting result leaves the equation native.
Function `10` has a seven-slot axis-alignment form. Slots 0, 1, and 2 are
same-type type-1 or type-2 coordinates for distinct first, second, and target
point keys. Slots 4 and 5 are the opposite-type coordinates for the first and
second point keys. Slots 3 and 6 are type-7 auxiliaries. The first and second
selected coordinates must be distinct, their opposite coordinates must agree,
both auxiliary values must resolve to zero, and the target must have a finite
selected coordinate with its opposite coordinate missing. With complete,
finite, unambiguous point rows, the equation asserts that the target's missing
opposite coordinate equals the shared opposite coordinate of the first and
second points. Any other function-10 argument shape, auxiliary value, point
identity, coordinate completeness, or coordinate relationship remains native.

Scalar-equality reconciliation is source-independent. It compares finite stored
`var_arr` row values with finite candidates from dimensions, relations, equation
forms, and coordinate solving; no source has precedence. A non-finite source or
any disagreement within a complete scalar-equality component leaves every member
of that component without a resolved scalar. A derived candidate cannot fill a
member of a conflicting component. The original stored rows remain retained in
their native variable record.

Complete native `ent_tab` rows are retained independently of whether `segtab`
is present, complete, or contains the same external identifiers. Cross-table
agreement is required only when deriving solved section topology.
The `dimtab_ptr` header retains its declared count and table-class reference
when no dimension row body validates.
A type-four dimension has diameter display semantics and stores a radius
scalar in its value body. Its dimension measurement is twice that scalar.
Other dimension types use their stored scalar as their dimension measurement.
Every decoded dimension row transfers as a neutral parameter with identity
scoped by its feature definition, external identifier, and repeated-row
occurrence. Dimension rows form an ordinal relation target only when the
number of decoded rows equals the declared count. An incomplete table does not
resolve a relation's dimension selector.
The `var_arr` header retains its declared count and table-class reference when
no variable row body validates; its derived point set is then empty.
The `segtab_ptr` header retains its declared count and table-class reference
when no segment row body validates.
After the class close of a positional table, each later row begins either
immediately, after one `e3`, or after a structural trailer. A trailer is an
optional attribute head, then `e3 e2 <values> e2`, and holds no other `e2`.
Other bytes between two rows are a damaged row, and the table is incomplete
even when the number of decoded rows equals the declared count. A later
row is admitted only when its complete fixed field sequence and final
compound-close decode within the table extent.
A type-10 `segtab` row is a full circle. It has no endpoint identifiers;
the second point slot is the structural value one, `cntrid` selects the center
point, and `radius` selects the ordinal radius or diameter dimension. A
type-three selected dimension stores the radius. A type-four selected dimension
also stores the radius; its diameter value is twice that stored scalar. The
positive stored scalar is the solved geometric radius in both forms.
The dimension join requires a complete dimension table and a unique type-10
external identifier; it does not require every declared `segtab` row to decode.
When the type-10 external identifier is not unique, the circular-size relation
remains native.
The unique type-10 circle and selected dimension transfer as a neutral radius
constraint for type three and a neutral diameter constraint for type four.
Other dimension types do not define the circle size or a circular-size
constraint.
A type-one `segtab` row is a point entity. Its first point slot is null,
its second point slot is the structural value one, and `cntrid` selects the
point key in `var_arr`. Complete point coordinates define the neutral sketch
point. Sense zero selects the whole point in solver incidences. Point
entities do not participate in `ent_tab` profile chains. Sense four selects the
same point as a point locus.
A type-47 `segtab` row is a centered construction line when `dir=[0,0,0]`,
the point slots are `[null,1]`, `cntrid` is present, `arcorient=0`, `verhor=0`, the
primary radius-reference slot is one, and the secondary radius-reference slot
is null. Point keys zero and one are the line endpoints; `cntrid` selects their
stored center point. Complete coordinates define the bounded neutral line only
when the stored center equals the endpoint midpoint and the endpoints are
distinct. Sense zero selects the line, senses two and three select its start
and end, and sense four selects its center. Other type-47 layouts remain
opaque.
The `order_table` header retains its declared count and table-class reference
when its first row or its later rows do not validate.
The `relat_ptr` header and its independent `skamp_ptr` and `triples_ptr` tables
remain present when a relation row body does not validate; preceding complete
relation rows remain ordered.
Within `skamp_ptr` and `triples_ptr`, a malformed later row does not invalidate
preceding complete rows or the declared table extent.
Derived equations and neutral constraints use a relation, incidence, or join
table only when all rows declared by that table decode. Complete prefix rows in
an incomplete table remain native records but cannot establish unique solver
identities.

A `var_arr` row type identifies a solver-variable namespace, not a physical dimension. Equation function, complete argument signature, and argument position select the numeric role. Type `0` can carry an angular difference or a section-coordinate distance. Type `6` can carry a polar angle or section-coordinate result. Type `7` is an auxiliary namespace and does not imply a zero value. An unsupported equation signature leaves the physical dimension unresolved. Missing scalar values remain distinct from stored zero. Section coordinates require the section placement before they become model coordinates.

The first `var_arr` row is the named field prototype between the table header
and schema close. It is a data row and contributes to the declared count;
positional replay rows follow the close.
The `f8` count is the exact total row count; bytes following that many rows do
not belong to `var_arr`.
An incomplete `var_arr` contributes no solved section coordinates. Complete
rows in an incomplete `segtab_ptr` remain independent section entities when
their `ext_id` values are unique among every decoded typed and opaque row. Such
rows supply standalone sketch geometry and solver-incidence loci, but the
incomplete table does not establish a complete profile, profile ordering, or
whole-table topology. Both table headers remain present with their complete row
prefixes.

`skamp_ptr` accepts the table wrappers `f1`, `f3`, and `f4 05`. Its named row
is the first counted row. A one-item named prototype may omit the inner item
trailer and use the outer table trailer to close its item schema. Positional
rows repeat the nested item schema for the first item, then store additional `ent_id`/`sense` pairs directly; `e2`
separates direct items when the item count exceeds two. The row trailer is
`f3` plus the table entity reference plus `e2`; a one-item row instead ends at
its item `e2`. The final row may end at the following named record, at a
following positional table header `f8 <count> f7 <class> fb e2 f7 <row-class>`,
or at a positional table wrapper `f4 04|05 f7 <class>` followed by either a
complete array header `f8 <count> f7 <class> fb e2` or the next structural
body marker. Solver
integer fields extend the compact-integer lattice with `c0..df XX YY`, equal
to `((head-c0)<<16)|(XX<<8)|YY`, and `ea XX YY ZZ`, equal to the unsigned
little-endian value `XX|(YY<<8)|(ZZ<<16)`.
The least-significant `status` bit is the constraint enable state: zero denies
the constraint and one enables it. Higher status bits are independent solver
state and remain in the native row. A disabled incidence does not supply point
equations, line orientation, radius equality, relation-operand binding, or
native-geometry role evidence. It remains an inactive neutral constraint and a
complete native incidence row. Defined incidence type, flag, and locus-sense
patterns retain their neutral constraint kind when disabled; saved coordinates
and unresolved carrier geometry are not required to satisfy an inactive
equation.
Every neutral definition, active or inactive, requires each selected locus to
match the emitted entity family. An incompatible candidate remains a native
incidence record.

For a two-item type-zero incidence, sense `2` selects the native first endpoint
and sense `3` selects the native second endpoint. Sense `4` selects an arc or
circle center. Sense zero on a type-1 point `segtab` row selects
that point as a whole-point locus. The two selected point loci coincide and map
to a neutral coincident-loci constraint. When both loci are arc or circle
centers, the same incidence maps to the neutral concentric constraint for those
two circular entities. Senses `2` and `3` establish an endpoint-bearing native
curve family when the underlying line, arc, or spline family is not otherwise
known. Sense `4` establishes a native circular family and retains its center
meaning without requiring solved center coordinates. Combined endpoint and
circular evidence establishes the native arc family. A generic native entity
without these incidence roles does not establish an endpoint or center locus.
When exactly one `segtab` row owns each referenced external identifier, this
incidence equates the corresponding stored `pointid` coordinates. A solved
coordinate on either endpoint therefore supplies the missing coordinate on the
other endpoint; conflicting solved coordinates remain distinct.
For an arc or circle operand, sense `4` selects its center. A type-14 incidence
stores a symmetry axis as a sense-zero line followed by two point loci selected
with senses `2`, `3`, or `4`. A type-3 incidence between a sense-zero line,
arc, circle, or spline and a selected point locus makes the locus coincident
with the curve and maps to a neutral point-on-object constraint. A type-3
disabled incidence retains that mapping when the carrier and selected circular
center have defined native geometry families. The disabled equation does not
require an evaluated carrier or center coordinate. A type-3
incidence between a sense-zero `segtab` point and a selected point locus
equates the point's `pointid` coordinate with the selected endpoint or
arc-center `pointid` coordinate and
maps to a neutral coincident-loci constraint. Solved coordinates propagate
across that equality under the same unique-row and conflict rules as type zero.
A two-item type-9 incidence with sense zero on one line and one point makes the
point coincident with the line and maps to a neutral point-on-object
constraint. Operand order does not change the line and point roles.
A two-item sense-zero curve incidence makes the curves perpendicular for type 5. When both operands are lines, type 7 makes them parallel and type 8 makes
them equal in length.
A two-item type-6 incidence with sense zero on two arcs or circles makes their
radii equal. A solved positive radius propagates through the connected radius
component. A solved arc center and endpoint supply their Euclidean distance as
the radius. A positive saved-arc or saved-circle radius anchors a connected
`segtab` radius component. Conflicting solved radii leave the component unresolved.
For an `arcorient = 0` arc these map to the neutral start and end loci,
respectively. A two-item type-four incidence makes the referenced entities
tangent at their selected endpoint loci.
A two-item type-three incidence has one sense-zero point entity and one
endpoint-selected entity; the point and endpoint loci map to a neutral
coincident-loci constraint. Two sense-zero point entities also map to neutral
coincident loci. The separate sense-zero-curve form maps to point-on-object as
defined above.
A two-item type-four incidence with sense zero on both curve entities maps to
an entity-level tangent constraint. Endpoint-selected operands map to the
explicit tangent-loci form. When exactly one operand has sense zero and the
other selects an endpoint, the selected endpoint's section-point identifier
selects the unique matching endpoint of the sense-zero line or arc. The two
matched endpoints map to the explicit tangent-loci form. No match or two
matches retain the native incidence. A disabled endpoint-selected incidence
retains the tangent-loci form when the endpoint carriers remain native
geometry; carrier evaluation is not required to satisfy the disabled tangent
equation.
A two-item type-nine incidence with sense zero on two lines makes the lines
collinear. The line-and-point form maps to point-on-object as defined above.
A one-item type-ten incidence with sense zero on an arc fixes its positive
sweep to 90 degrees. The corresponding type-eleven incidence fixes the
positive sweep to 180 degrees. These map to neutral fixed arc-angle
constraints. A nonzero sense or a non-arc entity does not satisfy either form.
A one-item type-twelve incidence with sense zero on an arc makes the arc's
start and end loci horizontally aligned. The corresponding type-thirteen
incidence makes those loci vertically aligned. These map to neutral
horizontal- and vertical-loci constraints. Solver activity controls whether
the alignment participates in the solved section; it does not change the
stored endpoint roles. In the affine section solver, an active type-twelve
form equates the two endpoint `v` ordinates and an active type-thirteen form
equates their `u` ordinates. A nonzero sense or a non-arc entity does not
satisfy either form.
A one-item type-thirty-three incidence with `flags = 34`, `sense = 10`, and a
unique bounded-curve operand maps to a fixed-entity sketch constraint for the
complete bounded curve; sense `10` does not select an endpoint or center. Other
one-item type-thirty-three incidences retain their type, flags, status, entity
identity, and item sense.
A one-item type-one incidence with sense zero makes the referenced line
horizontal. A one-item type-two incidence with sense zero makes the referenced
line vertical. The unary incidence establishes the referenced entity's line
family independently of its solver activity. A separate sense-`2` or sense-`3`
solver operand or a sense-zero type-35 target whose other operand resolves to a
point locus also establishes the line role when that entity's geometry remains
native. Other senses select a locus and do not define an entity-level
orientation constraint. Disabling the unary equation does not change the
referenced entity family.
A decoded type-5 `segtab` point is not a line from a unary orientation code
alone. An agreeing `verhor` without the complete type-fourteen axis form does
not promote it to an axis. The point row, its `verhor`, and the unary incidence
retain their separate source identities. An absent or conflicting `verhor`
does not supply an implicit axis, origin, second point, or point-alignment
equation.
A `segtab` row with coincident endpoint identifiers is an axis line when its
`verhor` selector agrees with its unary type-one or type-two incidence
and the row is the sense-zero axis operand of a type-fourteen symmetry
incidence. The coincident section point anchors the infinite axis; it is not a
point entity or a bounded line endpoint pair.
Stored horizontal/vertical selectors and unique type-one/type-two incidences
define the line's held `v`/`u` coordinate, respectively. For type three or type
nine, a selected point on such a line inherits that held coordinate from either
line endpoint. The equality propagates in either direction and does not
overwrite conflicting solved coordinates.
Type-five and type-seven line incidences propagate perpendicular and parallel
orientation, respectively, through their connected line component. A
contradictory incidence cycle or conflicting stored or unary orientation leaves
the component orientation unresolved.
When trim vertices bound a line whose stored endpoint coordinates are
incomplete, this resolved component orientation validates the trimmed line
carrier against the corresponding equal section coordinate. An unresolved or
disagreeing orientation does not define that carrier.
Stored point ordinates, held-coordinate line equations, signed linear
dimensions, coincidence, point-on-line, same-coordinate, and axis-symmetry
incidences form affine equation components independently for `u` and `v` except
where one symmetry equation joins three ordinates. A consistent component
supplies every uniquely determined ordinate, including values that require
simultaneous equations rather than one-way propagation. A contradictory
component supplies no derived ordinate; byte-stored non-conflicting ordinates
retain their values.
A three-item type-fourteen incidence stores a sense-zero line followed by two
endpoint-selected loci. The loci are symmetric about the line, in stored order.
When the axis is uniquely horizontal or vertical and its held coordinate is
solved, one solved locus determines the other by copying the coordinate along
the axis and reflecting the perpendicular coordinate through the axis. A
complete saved endpoint or center supplies a solved locus without introducing a
section-point identity.
A three-item type-fourteen incidence whose first item is a sense-zero type-5
point instead makes the following two selected loci centrally symmetric about
that point entity. Senses `2`, `3`, and `4` select the same endpoint and center
loci as other solver incidences. For each section coordinate, the two selected
locus ordinates sum to twice the point entity ordinate.
A disabled point-symmetry incidence retains that neutral form when the point
center and both selected loci have defined native geometry families. Solved
coordinates are not required to satisfy the disabled symmetry equation.
A two-item type-fifteen or type-seventeen incidence stores two endpoint or
center loci that share one sketch coordinate. Flag `1` selects the section `u`
coordinate and flag `2` selects the section `v` coordinate. This discriminator
defines the neutral same-coordinate axis without requiring solved locus
coordinates. A disabled incidence retains endpoint loci established by its
sense fields even when an emitted solver-only carrier has no section-point
identity. When both loci are solved, their selected coordinates must agree.
Other flag values and contradictory solved coordinates retain the native
incidence.
Types 30 and 31 store the same two-locus relation with a fixed coordinate:
type 30 selects section `v`, and type 31 selects section `u`. Their `flags`
field does not select the coordinate.
A two-item type-35 incidence whose operands resolve as one point locus and one
bounded line or arc places that point at the entity midpoint. The target entity
has sense zero. Sense `4` on a centered type-47 construction line selects its
stored center as the point locus. It does not make that centered line the
midpoint target or establish the other operand as a point entity. An independent
line or arc role must establish the sense-zero target. The point operand is
either a sense-zero point entity, the
center of a sense-zero arc or circle, or an endpoint or center locus selected
by sense `2`, `3`, or `4`. Exactly one operand pairing must supply a bounded
target and a point locus; zero or two pairings retain the native incidence.
Operand order does not change these roles. A circle, a type-25
section-reference line, and an axis line are not bounded midpoint targets.
A type-35 target role does not establish a midpoint target. The target is an
arc, or a line by its `segtab` row, its saved-section entity, or the line family
of its other incidence roles. An endpoint-bearing native curve without line or
arc evidence is not a midpoint target.
A sense-zero type-35 target whose geometry remains native and whose other
operand resolves to a point locus retains the native line-or-arc family. The
role does not select a line or an arc. Line evidence narrows the family to
line, and circular evidence narrows it to arc. The role narrows an
endpoint-bearing curve family to line-or-arc.
An unresolved centered type-47 construction line remains a native line carrier,
but its sense-four center is a valid midpoint locus. This center role does not
establish line coordinates or any other line geometry.
A two-item type-37 incidence with two sense-zero operands binds a projected
reference entity to the regular profile entity copied from it. The reference
entity identifier immediately precedes the profile entity identifier. The
profile entity occurs exactly once in the trim table. The relation retains the
ordered source and result identities independently of solver activity. Other
type-37 operand shapes remain native. A neutral projected-copy constraint is
valid only when both materialized source and result geometries are identical;
when both are materialized and differ, retain the native incidence.
An incidence item may reference a complete saved-section entity through its
`order_table.ext_id`. When its type/sense pattern has no neutral constraint
mapping, retain the incidence type, ordered entity identifiers, and sense values
as one native sketch constraint; the absence of a typed locus interpretation
does not remove the solver relation. `relat_ptr`, `skamp_ptr`, `triples_ptr`,
`order_table`, and saved-section entities remain valid when `segtab_ptr` is
absent; segment-dependent refinement is withheld without dropping those design
records.
A solver incidence entity identifier with no `segtab_ptr` or ordered
saved-section definition is a solver-only section entity. It retains one
construction-entity identity shared by every incidence in the sketch; its
geometry remains native. A unique non-conflicting line role from a two-line
type five, seven, or eight incidence retains the native line family. This line
evidence applies only to solver-only entities and does not replace the family
of a decoded `segtab` row. Sense `4` retains the native circular family
independently of solver activity; a
two-circle type-six incidence supplies the same role while active. Sense `2` or
`3` retains the native endpoint-bearing curve family; independent line evidence
narrows that family to line, while circular evidence narrows it to arc.
In a type-zero coincidence, a sense-zero solver-only entity paired with an
endpoint or center locus of a uniquely established carrier family retains the
native point family.
Conflicting family roles retain the generic solver-only family.
`skamp_ptr.id` is the incidence identity. A typed incidence requires exactly
one row with that identifier. Rows sharing an identifier remain separate native
constraints identified by their byte offsets.
Distinct `verhor`, `relat_ptr`, and `skamp_ptr` source records remain distinct
neutral constraints when they express equivalent equations; semantic
equivalence does not merge their source identities.
For an ordered saved line, senses `2` and `3` select its first and second stored
endpoints. For an ordered saved arc they likewise select the neutral start and
end loci, respectively.
Sense-zero saved lines participate in type-one horizontal, type-two vertical,
type-five perpendicular, type-seven parallel, type-eight equal-length, and
type-fourteen symmetry-axis incidences through their `order_table` external
identifier under the same arity rules as `segtab` lines.
A complete saved line whose two endpoints share exactly one section coordinate
supplies that fixed-coordinate orientation to its connected type-five/type-seven
line component.
A `segtab` line whose stored selector, unary type-one/type-two incidence, or
consistent type-five/type-seven component uniquely fixes one coordinate is an
unbounded axis-parallel line when both decoded endpoint values for that
coordinate agree. The other endpoint coordinate may remain unresolved and
does not define a finite extent.
For type-three and type-nine point-on-line incidences, that same complete saved
line coordinate supplies the missing coordinate of the selected `segtab` point.
For type-zero and type-three coincidence incidences, complete saved endpoint or
center coordinates supply missing coordinates of the coincident `segtab` point.
For type-fourteen symmetry incidences, it supplies the reflection coordinate
without introducing a section-point identity for the saved axis.

The first `triples_ptr` row is named and contributes to its declared count.
Positional rows contain `rel_id`, `eqn_id`, and `skamp_id` followed by `e2`;
the last row may terminate directly at the next structural or named record.
A typed relation requires exactly one `relat_ptr` row with its `rel_id`.
Rows sharing a `rel_id` do not inherit `triples_ptr` joins and remain separate
native constraints identified by their byte offsets.
A relation joined to exactly one incidence through `rel_id` and `skamp_id`
inherits that incidence's ordered section-entity references and locus senses.
It also inherits the incidence activity state: an odd `status` is active and an
even `status` is inactive. Activity transfers independently of whether the
relation has a neutral typed mapping. An absent or ambiguous incidence join
leaves relation activity unspecified.
When the incidence contains exactly two items whose senses resolve to section
loci, those loci define the measured endpoints in stored order. This join is
independent of whether the relation discriminator has a neutral typed mapping.
A type-zero relation with sign one or `f6`, a defined `dimtab_ptr`
selector whose dimension type is linear, and a two-locus joined incidence is
the Euclidean distance between the joined loci. A type-zero relation with sign
zero states an equality, with every operand-vector form. It has no distance and
no dimension: its `dimtab_ptr` selector is zero or `f6`, and a selector of zero
does not name the first dimension. When it replays no orientation incidence as
stated below, it stays native without a dimensional parameter. Of the relations
that state a distance, a nonempty incidence without
exactly two resolved loci remains an entity-level distance. A non-linear or
schema-defined selected dimension does not define a neutral distance. The more
specific operand-vector form below refines that distance to
horizontal or vertical endpoint loci; incomplete operand vectors do not discard
the incidence-backed distance.
A linear endpoint binding is rejected when its resolved parameter value differs
from the solved operand distance by more than `1e-9 * max(1, abs(value), distance)`.
An axis distance uses the absolute difference on its selected axis. A two-locus
distance uses the Euclidean distance. A rejected binding retains the native
relation and operands without a parameter and charges
`section.dimension-binding-contradiction`. This test only rejects the selected
parameter; it does not select a replacement parameter.
When the selected dimension is schema-defined with stored value zero, or when
a type-zero relation has sign zero and dimension selector zero while the two
endpoints of the joined line agree on the fixed coordinate, the same
type-zero linear operand vectors instead replay an orientation incidence only
when the relation joins exactly one active unary type-one or type-two incidence
on the same line, the vector point pair is that line's endpoint pair, and the
line's independent orientation selectors agree with the incidence kind. The
relation transfers as the joined horizontal or vertical line constraint without
a dimensional parameter.
A nonzero schema-defined value remains native.
The same locus and entity mappings apply when the joined incidence is disabled;
the resulting distance is inactive and does not require its equation to be
satisfied by resolved geometry.

Within the three four-slot `relat_ptr` operand vectors, `e5` expands to two
zero slots and `e6` expands to three zero slots. `e4` is the integer value one,
and `f6` is a null operand. Expansion is bounded independently at four slots
for each of `a`, `b`, and `c`.
After the three vectors, `f6` in the `sign` slot is minus one, and `f6` in the
dimension selector slot states that the relation has no dimension.
For relation types `9` and `21`, the complete duplicated-point profile
`a=[p,q,p,q]`, `b=[0,1,1,1]`, `c=[15,16,1,15]` can end with one `f5`
wrapper after the twelve logical integer slots. The wrapper is not an operand.
A complete compact integer is consumed before testing for that terminal wrapper.
Relation operand slots are typed by their owning production. Type `26` can
store a seven-byte positive-DICT real in `c[0]`, followed by the three integer
slots of `c`. Such a body is not twelve compact integer operands.

The relation discriminator is distinct from `ProSecdimType` and from an
incidence `skamp_ptr.kind`. A relation type does not by itself establish an
incidence equation. A complete incidence join supplies its own ordered entity
references, locus senses, and activity state. Several triples can name one
relation and distinct incidences; those incidences retain separate identities.
The relation row remains a separate source record. A missing or ambiguous join
does not establish a standalone equation from the discriminator or selector.

The tuples have relation-type-specific roles. A slot can hold a point key,
order-table internal identifier, radius key, selector, null, or scalar
coefficient. The complete relation type and a unique namespace join establish
a reference role. An integer projection does not make every non-null slot an
object index. The complete source tuples remain native data independently of
joined entity operands. A complete `triples_ptr` and `skamp_ptr` join supplies
its ordered entity and sense operands separately.

A type-zero relation with `a=[first_point,second_point,null,1]` and
`c=[15,16,15,1]` states one coordinate difference of two points. The vector `b`
states the axis: `[0,0,0,0]` selects section `u` and `[1,1,0,1]` selects section
`v`. Another `b` states no axis. Sign `1` states `second-first=+value` and sign
`f6` states `second-first=-value`, where `value` is the value of the selected
dimension. Sign zero states `second-first=0`; its dimension selector selects no
distance, as in every type-zero relation with sign zero. The form
`c=[15,16,15,24]` with sign zero and no dimension states the same equality.
A row of a dimension table that misses a declared dimension supplies no value.
Rows that state different differences for the same
point pair and axis define no solved coordinate. A row that names one point two
times states no difference.

A relation whose uniquely joined incidence is inactive takes no part in the
section solution. When that solution leaves a coordinate of such a relation
open, the decoder assumes that the saved section satisfies the relation and
completes the coordinate from it. No stored field states this. The assumption
changes no coordinate that the section solution has, and it charges
`section.inactive-relation-assumed` for each section that takes a coordinate
from it.

A type-zero relation with sign one or `f6`, vectors
`a=[first_point,second_point,null,1]`, `b=[0,0,0,0]` or `b=[1,1,0,1]`, and
`c=[15,16,15,1]` is a segment-aligned linear dimension.
Its dimension selector is a zero-based index into `dimtab_ptr`. The vector `b`
and the sign have the meaning above. The axis does not come from the `verhor`
of a line that joins the two points: where such a line has one, it agrees.
Only a linear selected dimension contributes this section-coordinate equation;
an angular or schema-defined dimension does not supply a length ordinate.
The two point identifiers denote endpoint or center loci owned by unique
`segtab` entities. An arc or circle center is a valid locus when its carrier
external identifier is unique. A segment spanning the pair is not required.
When a point key has more than one incident unique
carrier, its locus is ambiguous and the relation has no axis-specific neutral
constraint. Section `u` gives a horizontal distance and section `v` gives a
vertical distance. The selected `dimtab_ptr` row is the driving parameter
independently of whether both point coordinates are evaluated. When both are,
the test of a rejected binding above uses the difference on the stated axis.

A type-one relation whose selected dimension is angular and whose first
operand vector is `a=[first_entity,second_entity,null,1]` measures the angle
between two line entities. The first two values are internal identifiers in
`order_ptr`; the complete order table must map each uniquely to a distinct
`segtab` line. Their stored order supplies the two neutral angle operands. The
remaining operand vectors and the relation sign retain the native
angle-direction selectors.

A type-five relation with
`a=[first_point,0,second_point,0]`, `b=[center_point,10,0,1]`,
`c=[16,15,0,0]`, and sign `1` binds the selected linear dimension to the
unique arc whose endpoint pair, center, and `radius` dimension index match
those stored operands. Endpoint order does not affect the radius. The selected
dimension is the neutral radius constraint parameter, except that a type-four
dimension produces a diameter constraint whose parameter is twice its stored
radius.

A type-six relation with sign `1`, complete vectors
`a=[first_point,second_point,0,1]`, `b=[center_point,0,0,0]`, and a complete
four-slot `c` selector binds the selected linear dimension to the unique arc
whose endpoint pair, center, and `radius` dimension index match those stored
operands. Endpoint order does not affect the radius. The `c` selector must be
complete but does not select a different arc in this form. The selected
dimension is the neutral radius constraint parameter, except that a type-four
dimension produces a diameter constraint whose parameter is twice its stored
radius. An incomplete selector, incomplete dimension or relation table, or
ambiguous arc identity remains a native relation.

The `radius` field of an arc is a radius key. When the `var_arr` radius with
that key, or a type-14 relation on it, states a different radius than the
selected dimension stores, the radial constraint keeps the selected dimension
parameter and reports `section.dimension-binding-contradiction`. The field that
names the dimension of a type-five or type-six relation is open (SP-11).

A type-14 relation with `a=[radius_id,0,0,0]`, `b=[0,0,0,0]`,
`c=[15,0,0,0]`, and sign `1` binds the selected dimension value to the
type-three `var_arr` radius with that key. This value replaces the `dimtab_ptr`
row at the ordinal `radius_id`, which supplies the radius of a circle only when
no such relation supplies it. An arc's `radius` field selects the
same radius key. The solved center point and positive radius define its
unbounded circular carrier before both arc endpoints are available.
Only a linear selected dimension contributes a solved radius.
For a type-four diameter dimension, the propagated radius is the stored
dimension scalar; the diameter value is twice that radius.
The selected dimension is the neutral circular-size constraint parameter when
exactly one arc's `radius` field names that key and the selected dimension type
is linear. Type four produces a diameter constraint; other linear types produce
a radius constraint.
A non-linear or schema-defined selected dimension does not define a neutral
circular-size constraint.

The named `segtab` row before its schema close is likewise a data row. Its `type`, `dir`, `pointid`, `cntrid`, `arcorient`, `verhor`, radius, and `ext_id` fields contribute one segment to the declared table count.
A positional `segtab` stores its first row between the array header and the
class close:

```
S2D<N> 00 f8 <count> f7 <table-class> fb e2
f7 <row-class> <row> <gen_info> e3 e2 <known_ent_info> f2 f7 <table-class> e2
<later rows>
```

`<row>` has the fields and the `e2` close of each later row, and is a data row.
`<gen_info>` is empty or a sequence of these tokens: a compact integer, `f0`,
`f1`, `f7 <reference>`, `f8 <count>`, `ea` with three bytes, `eb` with four
bytes, and `e0 <byte> <name> 00`. `<known_ent_info>` is a compact integer
followed by a compact integer or `f6`. The first row is read only when
`<known_ent_info>` ends at the class close. A first row that does not end there
is not read, and its table is not complete. A positional segment table is
complete when the number of its rows, the first row included, equals the
declared count.
Positional rows may insert the two-byte `c0 80` or `c1 00` wrapper before
`type`. Either wrapper states construction class. A plain `type` states real
geometry. Named and positional rows use the same class and field layout.
Line, arc, point, and full-circle rows retain this class independently of
coordinates, `ent_tab` membership, and generated surfaces. A construction row
joins no profile chain, including a row listed in `ent_tab`. A compact `ext_id`
value of zero is an identifier; the `f6` control sentinel represents an absent
value. An unknown or truncated type wrapper leaves the row unread.

Rows with a shared `ext_id`, centered type-47 rows, type-25 reference rows,
and type-5 symmetry axes retain their stored class. A line row whose endpoints
do not resolve to a finite extent keeps its stored class and forms no profile.
A synthesized section endpoint is assumed to be construction only when at
least one row ends at its point record and every incident row states
construction. A real or unread incident class leaves the synthesized point
class unread. A center or endpoint without a point record also leaves its
class unread. On neutral projection, an entity with unread stored class is
assumed to be real when it belongs to the outline, and construction otherwise.
These assumptions report `feature.section-construction-inferred` once per
definition, only when applied.
A point entity with its own segment row retains that row's stored class.
Segment layouts outside the defined families retain the same fields and count
toward table completeness, but do not define neutral geometry.
`ext_id` is the neutral section-entity identity when exactly one `segtab` row
stores that value. Rows sharing an `ext_id` remain independent
entities with their stored classes identified by their row offsets and do not participate in profile,
trim, generated-carrier, or solver-incidence joins through that value.
Only uniquely identified segments propagate solved section coordinates.
Segment type `5` is an isolated point entity. It stores one defined `pointid`;
the second point slot is a control sentinel.

An arc radius is the distance from its center to an endpoint in `var_arr`. A trim-vertex identifier is distinct from a `segtab` point identifier.

For `arcorient = 0`, an arc traverses counterclockwise from its first endpoint
to its second endpoint about `cntrid`. Its angular start is the first endpoint
angle. Its angular end is the second endpoint angle advanced by a full turn
when needed to exceed the start. This order agrees with the `ent_tab`
start-to-end orientation. Other `arcorient` values have unread sense.

A saved arc's `t0` and `t1` state the angles of `end1` and `end2`, respectively,
in radians about its center in section coordinates. Each present parameter
must agree with its endpoint angle modulo a full turn within `1e-6` radians.
A disagreement leaves the saved arc's bounded geometry unread. An absent
parameter adds no condition. A bare `18` parameter is zero. The angular literals
are `11` pi, `12` pi/2, `13` 2*pi, `14` 3*pi/2, `15` -pi, `16` -pi/2, and `17` -2*pi.
The form `<n> <literal> <tail>`, with `n` in `00..02`, replaces the last
`n + 1` IEEE-754 bytes of the angular literal with `<tail>`. The positive
DICT lane and `31 <tail6>` form also encode saved-arc parameters.

`gsec2d_ptr.dimtab_ptr` stores ordered feature dimensions. Each row contains
`type`, `value`, `direct`, `aux_value`, and `ext_id`; type `0x0a` is an angular
dimension whose `value` is in radians. Types `0x01`, `0x02`, `0x03`, `0x04`,
and `0x05` are linear dimensions whose values use model millimeters. `ext_id` is the dimension identity
within the owning feature definition. A neutral parameter and any constraint
that selects it require exactly one `dimtab_ptr` row with that `ext_id`.
The named dimension prototype may carry a nested `dim_ref` table. Its header is
`f8 <count> f7 <entity-ref> fb e2`; the count includes the named prototype.
The named row stores `item_id`, `sense`, and a two-slot `point` array. A
positional replay row stores those fields in the same order. `item_id` and
`sense` are nullable compact integers. Each point slot is nullable; `e4`
encodes one and `e5` and `e6` expand to two and three zero slots respectively.
The first replay row follows `f1 f7 <entity-ref> e2`; later replay rows use
`f3 f7 <entity-ref> e2` separators. The nested table returns to its enclosing
dimension row at `f3 f7 <dimtab-entity-ref> e2`.
A distance dimension with exactly one non-null `item_id` reference and sense
`4` names the saved-section entity whose `entity_id` equals `item_id`.
The complete `order_table` joins this internal identifier to the `segtab`
external identifier through `int_id` and `ext_id`. Both identifiers and the
saved entity must be unique. The dimension value selects the endpoint length
or absolute section-axis difference. The saved endpoints and solved segment
endpoints must agree with that value. The reference applies only to a
millimeter dimension with a resolved value, and only when the operand reading
has no binding or a contradicted one; an accepted operand equation retains its
existing binding. A dimension of another unit, an unresolved value, a missing
or ambiguous join, or a disagreement leaves the relation as the operand reading
states it: an unbound relation stays native with its parameter, and a
contradicted one stays native without the parameter with
`section.dimension-binding-contradiction`.
`value` and `aux_value` are independently bounded scalar bodies. The encoding
and decoded numeric value of either field do not constrain the other field.
Every row is a neutral parameter. An undecoded value leaves its expression and
typed value unresolved without removing its identity. Repeated local identifiers use
occurrence-qualified parameter identities and names in source order, but no
constraint binds through that ambiguous identifier. Neutral parameter identity
includes the owning sketch-snapshot identity and `ext_id`; different snapshots
may reuse the same local `ext_id`. The parameter is owned by that snapshot's
sketch history feature. Repeated stored feature-definition identifiers use
source-offset-qualified native definition and sketch identities; repeated
parameter rows within one snapshot use occurrence-qualified identities in source
order. In positional dimension rows, a bare
`18` in the `aux_value` slot encodes zero and does not consume the following
compact `ext_id`.
Both slots of the labeled row and of a positional row use the section scalar
lane, which also states the width of a token without a value. The following
one-byte `direct`, `aux_value`, and compact `ext_id` fields therefore remain
aligned. Each unresolved form is a bounded token distinct from a scalar value
or expression.
Type `0x03` has radius display semantics.

A `segtab` line whose two endpoint identifiers each have complete type-1 and
type-2 `var_arr` values is the bounded segment between those two `[u, v]`
points when their normalized separation exceeds `1e-12`. Coincident endpoint
coordinates do not define a bounded line. A neutral ordinate requires exactly
one `var_arr` row with the point key and coordinate type, or repeated rows
whose defined values agree.
Complementary coordinate rows combine by point key. Conflicting values leave
the point identity unresolved. Type-3 radius keys do not define section-point
identities. The segment type wrapper supplies the entity class.
Every `segtab` row remains a section design entity when its carrier coordinates
are incomplete; incomplete coordinates affect evaluation, not entity identity
or attached constraints.
For relation-backed endpoint ordinates, `dir[0] = 0` and two equal defined
endpoint `u` values define a vertical carrier; `dir[1] = 0` and two equal
defined endpoint `v` values define a horizontal carrier. The carrier remains
unbounded until the trim-vertex graph supplies both endpoints.
The `verhor` value is also an equality constraint between the corresponding
endpoint ordinates: value `0` equates `u`, and value `1` equates `v`. A defined
ordinate therefore constrains the other endpoint to the same ordinate. An
unresolved ordinate can be derived only through its complete typed equality;
a stored full-width numeric value must agree and is not replaced by a dimension
with the same bare key.

The `ent_tab` start and end vertex identifiers orient each trimmed entity.
Connected components of this incidence graph are profile chains. A component
is closed when every vertex has degree two and open when exactly two vertices
have degree one; any other degree pattern is not a profile chain.

When `ent_tab` is absent or its bucket frame is incomplete, emitted real line
and arc `segtab` rows in a complete segment table use their two
`pointid` values as the incidence graph. A connected component is a profile
loop only when every point has degree two and traversal consumes every row and
returns to its starting point. Open, branched, isolated, and incompletely
decoded components retain their stored class and form no profile. For `arcorient=0`, profile
traversal from the first `pointid` to the second uses the analytic arc forward.
The `reversed` flag records traversal against that order.

A `crv_array` row carries face-side references and successor curve identifiers.
A directed ring follows same-face successors and returns to its first side.
Each ring uses each of its sides once. Boundary ownership, a surface carrier,
chart, endpoint geometry, and face-surface sense are separate bindings.

A native planar face can have multiple disjoint outer cycles. An outer cycle
can contain lines and circular arcs, including arcs whose stored interval
exceeds a half-turn. Each inner cycle lies inside one outer cycle. Disjoint
outer cycles have disjoint axis-aligned bounds. A circular arc contributes
bounds over its stored interval, including the circle's axis extrema that lie
inside that interval. A planar face
region has one outer boundary and zero or more inner boundaries. A face with
one closed loop has one outer boundary.

A generated-table identifier that occurs as a `crv_array` face side binds
that face-reference identity and its edge uses. An unresolved surface row
supplies neither a carrier nor face sense. Table class and adjacency alone do
not establish a surface kind, carrier, or orientation.

Two parallel circular cylinders in strict secant position intersect in two
generator lines parallel to their common axis. Intersecting their transverse
circles gives the two line origins. The edge's paired solved endpoint orbits
select one generator when exactly one candidate contains both endpoints.

A circular cylinder whose axis contains a sphere center intersects the sphere
in two circles when the cylinder radius is strictly less than the sphere
radius. The circles have the cylinder radius and lie at signed axial offsets
`±sqrt(Rs² - Rc²)` from the sphere center. The edge's paired solved endpoint
orbits select one circle when exactly one candidate contains both endpoints.
Equal radii produce the single equatorial circle.
Intersecting every candidate circle with an additional incident plane supplies
a topological vertex only when all carrier intersections reduce to one point.
That unique model-space intersection is a neutral point independently of
whether every edge and face in its native B-rep component is evaluable. It is
also a neutral topological vertex only when an emitted edge uses its half-edge
orbit.

For a native edge on a derived intersection-line carrier, the oriented start
vertex is the carrier origin and the unit vector from start to end is its
direction. The edge interval is `[0, length]`. Exact source parameterizations
are not replaced by this construction. For an exact line with origin `O` and
direction `D`, each solved endpoint `P` has native parameter
`dot(P - O, D) / dot(D, D)`; the edge interval is the ordered pair of those
parameters. Periodic carriers require an independent arc-selection rule and do
not acquire an interval from endpoint positions alone. For a circular or
elliptical edge, the midpoint of a complete straight face pcurve maps through
the face surface to the interior of exactly one of the two conic arcs between
the solved edge endpoints. Ellipse parameters normalize coordinates by the
major and minor radii before applying `atan2`. The selected arc supplies the
ordered angular interval. Coincident endpoints select a full-turn interval
when the mapped midpoint is antipodal to the endpoint. Every endpoint-matching
pcurve on an evaluable adjacent face must select the same interval.
When every transferred use of a periodic conic edge is a one-half-edge closed
native loop, its half-edge orbit binds the same solved vertex at both ends, and
no native pcurve candidate is present, the loop defines one full carrier
period. The seam vertex parameter `t` defines the increasing interval
`[t, t + 2π]`. A multi-edge loop or any native pcurve candidate requires the
independent arc-selection rule above.

For a parabola with vertex `O`, focal distance `f`, major direction `X`, and
transverse direction `Y = axis × X`, the native parameter of point `P` is
`dot(P - O, Y) / (2f)` and its major coordinate is `f t²`. For a hyperbola
with center `O`, major radius `a`, minor radius `b`, major direction `X`, and
transverse direction `Y`, the positive-`X` branch parameter is
`asinh(dot(P - O, Y) / b)` and its major coordinate is `a cosh(t)`. Negating
both in-plane directions represents the opposite branch. Paired solved edge
endpoints must belong to exactly one hyperbola branch. A nonperiodic conic edge
interval is the ordered pair of its endpoint parameters.

A plane normal to a torus axis at axial offset `z` intersects the torus in circles of radii `R ± sqrt(r² - z²)`. At `|z| = r` the two roots coincide in one contact circle. At `|z| < r` the edge's paired solved endpoint orbits select one circle when exactly one positive-radius candidate contains both endpoints. A zero-radius horn-torus root is a point and does not define a curve.

A plane containing a torus axis intersects the torus in its two meridian
circles. Their centers are `C ± R radial`, where
`radial = normalize(plane_normal × torus_axis)`; each circle has radius `r`,
lies in the plane, and contains the torus axis direction. The edge's paired
solved endpoints select one meridian circle when exactly one candidate contains
both endpoints. A parallel plane not containing the torus center does not use
this construction.

A cylinder coaxial with a torus intersects it in one tangent circle when the cylinder radius equals the torus outer radius `R + r` or its positive inner radius `|R - r|`. The circle lies in the torus central plane, has the common axis, and has the cylinder radius. A cylinder radius strictly between the torus radial extrema produces two circles at axial offsets `±sqrt(r² - (Rc - R)²)` from the torus center. The edge's paired solved endpoint orbits select one circle when exactly one candidate contains both endpoints. Radii outside the torus radial interval do not intersect it. A cylinder whose axis is perpendicular to the torus axis, lies in the torus central plane at distance `R` from the torus center, and has radius `Rc = r` is tangent to the torus along one meridian circle centered at the closest point on the cylinder axis to the torus center, with the cylinder axis as normal and radius `Rc`.

When a multi-sample (`N > 2`) two-chart pcurve between two placed surfaces holds one parameter (`u` or `v`) constant on an incident NURBS surface and the extracted NURBS isoline agrees pointwise with both incident surface charts at every stored sample within stored-sample tolerance, that isoline supplies the curve carrier; when both incident surfaces are NURBS surfaces whose isolines both agree at every stored sample and segment midpoint, they name one shared carrier rather than a conflict. A single-face (`face_0` or `face_1` zero) multi-sample (`N > 2`) NURBS boundary pcurve with one constant parameter likewise extracts that NURBS isoline when every sample agrees with the surface chart, and a two-sample (`N = 2`) pcurve extracts a NURBS isoline when both endpoints match both charts and interior samples along the isoline satisfy the companion analytic surface's signed distance or an agreeing companion NURBS isoline within stored-sample tolerance. Stored pcurve sample agreement against a solved circle or ellipse compares both out-of-plane distance and linear in-plane radial distance against the stored-sample tolerance scaled by the larger of unity, the carrier radius, and the sample coordinate magnitude. Sampled planar arcs (`N >= 4`) are fitted by least-squares circle estimation within stored-sample tolerance when their chord sagitta exceeds ten times that tolerance.

A sphere whose center lies on a torus axis reduces their intersection to two circles in the axial meridian plane: one centered on the axis with the sphere radius and one centered at the torus major radius with the tube radius. External tangency or non-concentric internal tangency of those meridian circles produces one point with positive radial coordinate and therefore one model-space circle about the torus axis. A strict secant produces two meridian points and therefore two model-space circles. The edge's paired solved endpoint orbits select one circle when exactly one candidate contains both endpoints.

Two externally or non-concentrically internally tangent spheres have one common
point on their center line. That point is a unique topological vertex when it
also lies on every other incident carrier; it is not a zero-radius curve.
A plane tangent to a sphere likewise contributes its projected contact point
to vertex incidence without creating a zero-radius circle.

Two coaxial tori reduce their intersection to their tube circles in a shared axial meridian plane. External tangency or non-concentric internal tangency of the tube circles produces one point with positive radial coordinate and therefore one model-space circle about the common axis. A strict secant produces two meridian points and therefore two model-space circles. The edge's paired solved endpoint orbits select one circle when exactly one candidate contains both endpoints.

A circular cone and a coaxial sphere intersect in one circle when substitution of the cone radial function into the sphere equation produces one repeated axial root. For cone radius `r0`, slope `k = tan(a)`, and sphere center at axial coordinate `c` from the cone origin, the axial equation is `(1 + k²)t² + 2(r0 k - c)t + r0² + c² - Rs² = 0`. A zero discriminant gives the single tangent circle at axial coordinate `t`; its radius is `|r0 + kt|`. A positive discriminant gives two circles. The edge's paired solved endpoint orbits select one circle when exactly one candidate contains both endpoints.

A circular cone and a coaxial cylinder of radius `Rc` intersect in two axis-normal circles. For cone radius `r0` and slope `k = tan(a)`, their axial coordinates are `(Rc - r0) / k` and `(-Rc - r0) / k`; both circles have radius `Rc`. The edge's paired solved endpoints select one circle when exactly one candidate contains both endpoints.

Two coaxial cones whose positive transverse quadratic forms are proportional reduce their intersection to equality between scaled signed linear radial functions. This includes equal ratios with aligned principal frames and reciprocal ratios with exchanged principal frames. With the first cone's axial coordinate `t`, the second cone's axis alignment `d ∈ {-1, 1}`, its origin at first-axis coordinate `c`, and positive metric scale `m` defined by `M2 = m² M1`, the radial functions are `q1(t) = r1 + k1t` and `q2(t) = r2 + dk2(t - c)`. Each equation `m q1(t) = s q2(t)` for `s ∈ {-1, 1}` contributes one axis-normal section with first-frame radii `|q1(t)|` and `ratio1 * |q1(t)|` when its linear coefficient is nonzero and the radius is positive. Ratio one produces a circle; every other positive ratio produces an ellipse. An identity for either sign means the cone surfaces coincide and does not define an intersection curve. The edge's paired solved endpoints select one section when exactly one candidate contains both endpoints.

A circular cone and a coaxial torus reduce their intersection to the two signed cone lines and the torus tube circle in a shared axial meridian plane. For cone axial coordinate `t`, signed radial sense `s ∈ {-1, 1}`, torus major radius `R`, minor radius `r`, and torus-center axial coordinate `c` from the cone origin, each branch satisfies `(s(r0 + kt) - R)² + (t - c)² = r²` and contributes only roots where `s(r0 + kt) > 0`. Each retained root defines an axis-normal circle of radius `|r0 + kt|`. Repeated roots define tangent circles. The edge's paired solved endpoints select one circle when exactly one candidate contains both endpoints.

An analytic carrier pair transfers its sole intersection-curve candidate when edge endpoints are unresolved. When solved edge endpoints exist, they must lie on the candidate. When the pair produces multiple curve candidates, transfer requires paired solved endpoints contained by exactly one candidate.

Every uniquely identified transferred analytic surface is available to the native topology solver as its model-space carrier. This includes planes derived from feature geometry even when the plane has no independently complete row-local placement frame.

A transferred NURBS boundary curve supplies a face plane when its complete knot
and control-point record has no weight lane or a finite positive weight lane
and the control net contains three non-collinear coplanar points. A non-periodic degree-one NURBS
boundary supplies a boundary line when every control point is collinear with
its first and last points and it has no weight lane or a finite positive weight
lane. Invalid,
degenerate, non-coplanar, or non-collinear control nets do not supply a plane
or line.

A plane with any two cylinder, cone, or sphere carriers restricts both carrier
quadrics to conics in an orthonormal plane chart. The determinant of their
quadratic Sylvester matrix is a polynomial of degree at most four in one chart
coordinate. Every real resultant root is paired with the common real roots in
the other coordinate and refined against both conic equations. A topology
vertex is emitted only when exactly one resulting point satisfies every
incident carrier. Proportional coaxial cones use their exact section reduction
before this general resultant path.

Two independent planes define a model-space line. Substitution of that line
into any cylinder, positive-ratio cone, or sphere quadric gives a polynomial of
degree at most two. Its real roots are the complete candidate set, including a
single linear root when the quadratic term vanishes. A topology vertex is
emitted only when one candidate satisfies every incident carrier.

A plane normal to a circular cone axis intersects it in one circle away from the apex. Substitution of an oblique plane basis into the cone equation yields a diagonal quadratic whose signs distinguish ellipse, parabola, and hyperbola carriers. Completing the square gives the conic center or vertex, in-plane principal direction, radii, and parabola focal distance.

A positive-ratio elliptical cone uses local frame coordinates
`x² + (y / ratio)² = (radius + axial * tan(half_angle))²`. A plane normal to
its axis intersects it in an ellipse with major-frame radius equal to the
absolute local radius and minor-frame radius equal to that radius times the
ratio. Intersecting two independent planes produces a model-space line; direct
substitution into this equation yields a quadratic. One retained root defines
a topological vertex, while two roots remain ambiguous without another
selector. Substituting an arbitrary plane chart into the cone equation produces
a symmetric two-variable quadratic. Orthogonal diagonalization gives its
principal directions; the eigenvalue signs and completed-square constant
define an ellipse, parabola, or hyperbola with exact model-space frame and
radii or focal distance. For a plane through the cone apex, the constant and
linear terms vanish. The determinant of the remaining homogeneous quadratic
distinguishes no generator, one tangent generator, and two secant generators.
The edge's paired solved endpoint orbits select a generator when exactly one
of two lines contains both endpoints. Coaxial-surface and
surface-of-revolution reductions require `ratio = 1`.

## 6. Features and datums

A surface row's `feat_id` identifies its generating feature. A current body
face on that surface proves that the feature is active. The join requires a
unique visible surface row, a unique feature identity, and a face whose shell
and region belong to the current body. Retained surface rows and non-visible
geometry supply no active-state proof. A feature without this proof has an
unstated suppression state; later features can consume all its faces.

`MdlStatus` creation-event rows retain feature identities. In `typed_data(MTTyped_CreateData).created_features`, `feat_id` owns `icon_name` and `ft_type`; `prev_feat_id` is a preceding feature identity. These fields do not identify an input body. Display text that names an operation does not change its feature identifier into a body identifier. Generated surface ownership binds result geometry to a feature and does not select the material body changed by that feature.

`MdlStatus` item names can contain feature-kind text as `<Kind> id <N>`. A
name alone does not select a current native candidate; same-ID names project a
common operation only under the agreement rule below. A generic material name
describes a sweep family only through an admitted recipe or the feature form
of its section-sweep row. Kind names include
`Annotation Feature`, `Cross Section`, `Datum Plane`, `Round`, `Chamfer`,
`Protrusion`, `Extrude`, `Revolve`, `Hole`, `Cut`, `Draft`, `Mirror`, and
`Surface`. Reference-backed `Thicken <decimal-ordinal>` and
`Fill <decimal-ordinal>` names identify thicken and filled-surface operations.
A class-`942` `Surface` operation with an `Extrude <decimal-ordinal>` reference
identifies a sheet extrusion. The operation creates an independent quilt
rather than performing a solid boolean.
The fill operation creates a planar quilt from one closed sketch boundary. It
has no adjacent support faces, imposes positional continuity at the boundary,
and does not merge the result into an existing quilt.
Exactly one section transform bound to a Fill feature selects its section
definition by definition identifier and section offset. If the Fill has no
bound section transform, exactly one definition owned by the Fill supplies the
sketch boundary. Multiple bound transforms, an unmatched bound transform, or
competing owned definitions leave the boundary unresolved. The selected sketch
identity transfers independently of sketch placement and profile resolution.
`Merge <decimal-ordinal>` identifies a surface-merge operation.
Root feature-definition class `946` identifies the same surface-merge family
when the current-state record omits its display name. The class value does not
encode face selection or merge operands.
The operation merges coincident boundary entities of its input quilts and
retains the result in the quilt namespace. It does not create a solid body.
For a surface-merge feature, each entry in a class-`100` generated-entity table
names the base input entity. The input is established only when exactly one
preceding feature-generated class-`200` entry has the same entity identifier.
The `qlts_affected` array is the ordered roster of every quilt participating in
the merge, including the base input. Each quilt identifier occupies the
feature-generated entity namespace and joins to its generating feature through
the equal identifier of a class-`200` entry.
For each joined quilt, the generating feature's unique class-`100` entry with
the same entity identifier supplies the corresponding table surface identifier.
That surface identifier must resolve to exactly one surface row owned by the
generating feature; otherwise the quilt remains a native selection.
In a compact class-`946` replay row, an `f7 150` anchor precedes the counted
removed-entity array and its `01 e3` close. The affected-geometry and
affected-edge arrays follow, then `f0 f7 153`, the affected-quilt array, and a
suffix that repeats the replay-row identifier. Each affected-array position
inherits its count from the preceding class-`946` row in the same feature
stream when its `f8 <count>` opener is omitted. A named row supplies the same
state through `geoms_affected`, `edgs_affected`, and `qlts_affected`.
`Extrude <decimal-ordinal>` identifies an extrusion operation.
`Intersect <decimal-ordinal>` with exactly one feature-owned class-`29` entity
table containing materialized surfaces identifies a section-shape operation
that creates curves at the intersections of two selected shape sets.
`Boundary Blend <decimal-ordinal>` identifies a boundary-surface operation.
`Protrusion` and `Cut` identify generic material-addition and material-removal
labels, not a linear or rotational family. A stored `protrevolve` beside a
`Protrusion id` label does not by itself establish the current recipe. When every `AllFeatur` row of the
feature is a class-916 or class-917 row with the same `feat_type_ptr.form`,
that form is an independent family: form `1` selects extrusion and form `2`
selects rotation. A stored
recipe of the other family conflicts with the form, and neither then selects
the family. Without an independently admitted current
procedural family, retain a generic material feature as Native with its
parameters and source identity. An admitted `protextrude` or `cutextrude`
selects extrusion, while `protrevolve` or `cutrevolve` selects rotation;
unresolved construction operands do not change an established family.
For `Protrusion`, `Cut`, `Extrude`, `Revolve`, and numbered `Extrude` or
`Revolve` operations, exactly one feature-bound section transform selects its
matching section definition.
Without a feature-bound transform, exactly one definition owned by the feature
selects the section. The selected section supplies the native profile identity
independently of whether the sweep direction or axis and termination resolve.
Multiple transforms or competing owned definitions leave the profile unresolved.
The German operation-family names `Bezugsebene`, `Rundung`,
and `Schräge` denote the same datum-plane, round, and draft families as
`Datum Plane`, `Round`, and `Draft`, respectively. `Annotation Feature` is a
non-modeling annotation container.

For a root schema class `927` Draft feature, the sole class-`209` entry across
the feature-owned generated-entity tables supplies the neutral plane when its
entity identifier is in that table's materialized-surface roster, resolves to
exactly one `srf_array` row, that row is a plane, and its `feat_id` equals the
Draft feature identifier. The enclosing table class is not part of this rule.
The neutral-plane selection uses the native
`creo:visibgeom:surface#<surface-id>` identity. Missing, duplicate,
unmaterialized, foreign-owned, non-plane, or otherwise ambiguous class-`209`
carriers leave the neutral plane unresolved. Class-`224` and class-`230`
entries do not by themselves define the drafted-face selection.

`Cross Section` and its German operation-family name `Querschnitt` are
non-modeling cross-section definitions. A current-state `Body` or `Körper`
record with no recipe, root feature-definition class, or operation-selecting
reference name is a solid-body model-tree node. A `Surface` record under the
same conditions is a surface-body model-tree node. A recipe, root class, or
operation-selecting reference name takes precedence and identifies the
corresponding modeling operation. `Mirror` identifies a reflection operation.

`MdlStatus.mod_track_data.rec_arr` stores a modification audit trail. A named
`mtrack_record_ptr` prototype includes the action, item identity, attributes,
comments, parent-record reference, user, modification timestamp, item name,
and typed action data.

The timestamp prototype declares `tm_sec`, `tm_min`, `tm_hour`, `tm_mday`,
`tm_mon`, and `tm_year`, followed by `item_name`. `tm_mon` is zero-based;
the calendar year is `1900 + tm_year`. The compact timestamp form is
`e2 <tm_sec> <tm_min> <tm_hour> <tm_mday> <tm_mon> <tm_year>`: six compact
integers, with `tm_sec` in `[0, 60]`, `tm_min` in `[0, 59]`, `tm_hour` in
`[0, 23]`, `tm_mday` in `[1, 31]`, and `tm_mon` in `[0, 11]`. A positional
`item_name` that follows this form starts at the byte after `tm_year`. The
`tm_year` byte is a timestamp field also when it is a printable character; it
is not part of the item name.

Operation names end in ` id <N>` or ` ID <N>`; the stored case follows the
name's localization. Multiple operation names with the same feature identifier
are ordered stored-state candidates. No candidate is the current state without
a state selector. State ordinals are local to one feature identifier and
increase in byte order from zero. Each candidate retains the name bytes, the
`id`/`ID` spelling, and the name offset. Same-ID
candidates define a common operation only when their operation family, recipe,
root schema class, and parent identifier agree. Agreement does not identify a
current native candidate. A recipe-only state has no stored operation name.

Audit order, timestamps, and a sole name do not select a current native
candidate. Current operation semantics require independently owned
current-model records and exact identity joins. Missing evidence leaves the
operation unresolved.

`MdlRefInfo` feature-reference entries encode
`<own-ref-id> <reference-type> <feature-id> <name> 00 <own-ref-id> <new-id> <attributes>`.
The identifiers, the type, and the attributes are compact integers; an
identifier can have the packed form `c0..df XX YY`. `new-id` equals
`own-ref-id`. The two closing identifiers delimit the entry and must equal its
opening `own-ref-id`. An entry with feature identifier zero and an empty name
refers to no feature. Its three `own-ref-id` lanes can have the form
`f5 <high> <low>`.

The entries are the elements of a reference list. A positional list opens with
`<feature> f6`, an optional `f7` class reference, and
`f8 <count> f7 <array-class> fb e3 f7 <array-class + 1>`; the first entry
follows this class reference and the later entries have none. A labelled list
opens with `e0 00 ref_info_arr 00 f8 <count> f7 <array-class> fb e3`. Its first
entry stores its fields under the labels `id`, `type`, `feat_id`, `feat_name`,
`own_ref_id`, `new_id`, `attributes`, and `srch_keys`; its later entries are
positional. The class numbers differ between files. After its attributes an
entry stores its search keys, either as `f8 <count>` and that number of
identifiers or as identifiers alone, then an optional `f1 f7 <array-class>`.
A key of an entry whose `own-ref-id` has the form `f5 <high> <low>` can have
this form too, or be a plain identifier. A key of another entry never has it.
The search keys of an entry of type `3` are the identifiers of sketch curves of
the named feature. In the entity table of that feature, an entry of class `533`
names each curve. Its body opens with the identifier of the section entity that
draws the curve, then `f6`.
`e3` separates two entries. A list ends at its stored count. A list that breaks
off before its count keeps the entries that closed and reports
`reference.list-incomplete`. An entry that follows a class reference
`f7 <class>` outside a list is also a name entry.

The feature identifier joins the stored name to the step of the model feature
with that identifier. An operation name from the current-state record takes
precedence over the reference name. Multiple names for one feature define a
display name only when their bytes agree. A step that has no name because its
reference names disagree reports `feature.reference-names-differ`.

A user can edit a display name, and its language follows the user interface.
A reference name therefore labels a step and selects no operation. Only the
name of an entry after the class reference `f7 71` supplies an operation
family, a sheet-extrusion form, or the model identity of a feature row.

The current-state record's root schema class selects the operation definition.
Feature rows supply a schema class only when the current-state record does not
carry one and all rows for that feature agree on one class. Row order does not
override the current-state class. The current state's recipe and parent
identifier likewise define the neutral operation family, Boolean effect,
source tag, parent, and dependency. Multiple recipe bindings for one feature
must agree on the recipe, root schema class, and parent identifier.

Within one current-state record, `protextrude` identifies an additive linear
section sweep, `cutextrude` identifies a subtractive linear section sweep,
`protrevolve` identifies an additive rotational section sweep, and
`cutrevolve` identifies a subtractive rotational section sweep. The recipe
name precedes the `<Kind> id <N>` operation name and applies to that feature
state when it is the sole complete recipe name in the bounded record. Multiple
DEPDB bindings for one feature apply only when their recipe, schema class, and
parent identifier agree. Conflicting recipe candidates leave the recipe,
recipe-bound schema class, parent, operation family, and Boolean effect
unresolved.
DEPDB stores the same join in
`f7 <record-ref> <feature-id> <schema-class> f6 <parent-id> <display-name> 00 f6 00 <recipe> 00`.
The feature identifier owns the operation even when no localized `ID <N>` name
is present. When such a name is present, the shared feature identifier decorates
the recipe operation with that display name. The record reference, feature
identifier, schema class, and parent identifier are compact integers.

A `feat_defs_<id>` record-name identifier in `FeatDefs` or `DEPDB_DATA` belongs
to the feature-definition record namespace. In a labelled definition,
`e0 01 feat_id 00 <canonical-reference> e0 00 gsec2d_ptr 00` identifies the
owning modeling feature and joins `MdlStatus` and `AllFeatur`; `f6` in this slot
is null. When `feat_id` is null, the unique `DatumIds` generated table
containing the section's `sketch_plane_entity_id` identifies the owning
modeling feature. The definition and feature identifiers are not
interchangeable.

A definition instance selects geometry, placement, and operation semantics by
its bounded record identity. The `feat_defs_<id>` value alone identifies an
instance only when exactly one bounded definition carries it. When the schema
identifier repeats, the absolute `gsec3d_ptr` offset qualifies the instance and
joins its section transform; an identifier without that offset remains
ambiguous.

An instantiated positional definition begins at
`e0 01 feat_id 00 <canonical-reference> e0 00 ref_model_info 00`. The reference
is its owning modeling feature identifier. This boundary ends the preceding
labelled template or positional instance.

The `feat_id / ref_model_info` owner can contradict the datum-table references.
The decoder assumes the unique datum-table owner when both features have
linear or rotational single-section forms, the stated feature owns a different
section's plane, and its table does not list this section's plane. This
assumption charges `section.owner-inferred` only on the changed-owner path.
A schema definition can start with a feature array:
`[f1|f2|f3] f8 <count> f7 <array-class> fb e3`. Its first feature stores
labelled `id`, null `symbol_key`, and `model_type = 2`, or the positional head
`f7 <entry-class> <feature-id> f6 02`. This wrapper can contain a placement
record of an enclosing feature and a section with a different datum-table owner. The decoder assumes the
unique table owner for that section and charges the same code. When that
feature already has its own section record, the wrapped record keeps no owner,
and the note says so. The enclosing
placement record alone does not identify the section owner.
A section record that states no owner takes the unique datum-table owner only
when no other section record of the model definitions states that feature.
A shared datum does not select an owner. Generated faces can refuse an owner;
they do not select between section definitions. Sections that still claim one
feature are placed only when each states a complete frame and all these frames
agree, as in a repeated record of one section. Otherwise they remain unplaced
and charge `section.frame-unresolved`.

Datum-table discovery uses physical rows independently of model-feature admission.
An `AllFeatur` row
starts at the section payload boundary or after `e3`, with a nonzero packed
feature identifier, two through fifteen attribute bytes without `e3`, and
`e3 f6 <root-class> e1`, where the root class is at least 911. The next such
head bounds the row. A complete `dtm_id_tab` prototype establishes its array
class for the stream. Positional datum tables use that class and its entry
class plus one, including in rows outside the model-feature list.

An unlabeled positional definition begins at `e3 S2D<digits> 00`. The next
such boundary ends the instance. A uniquely keyed `ent_tab` selects the unique
unclaimed feature whose nonempty class-200 source-entity identifier set exactly
equals its `ext_id` set. When no exact candidate exists, the source-entity set
must be contained in the instance's `order_table.ext_id` set. In either form the
feature must select exactly one unlabeled instance. Definitions without this
reciprocal unique join have no owner. They remain section definitions and
retain their complete bounded body. Replay order does not define feature
identity.

A sketch feature and the feature that uses the sketch can each store the
section. Both copies have the same entities, so the entity join cannot tell them
apart. Their sketch planes differ, and each plane is in the `dtm_id_tab` of its
own feature. A feature whose table lists the plane of exactly one unlabeled
instance therefore takes no other instance through the entity join.

A section definition, labelled or replayed, that the joins above leave without
an owner and whose placement record states a sketch-plane identifier is owned
by the feature whose `dtm_id_tab` datum table lists that identifier. When no
feature's table lists it, or the tables of more than one feature list it, the
definition keeps no owner.

An unowned instantiated saved section joins the unique unclaimed feature whose
nonempty class-200 source-entity identifier set exactly equals the section's
uniquely keyed `ent_tab.ext_id` set, provided that feature selects exactly one
such section. This join assigns the canonical feature owner and preserves the
stored `feat_defs_<id>` schema identifier. A partial, competing, or reused set
does not assign an owner.

`DEPDB_DATA` and each complete bounded `AllFeatur` feature row store an
internal sketch-datum chain. A procedural recipe feature
`F` immediately followed in feature-state order by a non-recipe feature
`F + 1` owns the unique section definition whose `gsec3d_ptr.sketch_plane`
entity is `F + 2`. The intermediate feature is the section datum. Its plane frame is the resolved
section placement frame: origin, section normal, and section u axis. When more
than one definition within the same complete source-owner range selects the
same sketch-plane entity, the chain alone does not select one definition.
Repeated sketch-plane identifiers across distinct physical `AllFeatur` rows
are not competing regeneration snapshots: the row identities remain distinct.
For the bounded class-916 pattern-member form, each canonical row identifier
precedes its own header and root-schema declaration. The repeated section
records retain that physical separation even when a member identifier is
absent from the decoded visible/current feature namespace. Skipping a row from
that namespace must not extend a preceding row's ownership through it. A definition is eligible for this join only while its byte offset lies
inside the complete source range that contains it. When the definition is
contained by an `AllFeatur` row, `F` depends on that row's saved-section
history feature; the row context does not replace the section-definition
identifier or select the modeling operation.

In `DEPDB_DATA`, `gsec2d_ptr 00 e0 0a name 00 S2D<digits> 00` begins a
labelled section definition. Its labelled table records define the positional
table classes used by following unlabeled `S2D` definitions. The next labelled
`gsec2d_ptr`, unlabeled `S2D`, or feature-definition record ends its body.
A labelled feature-definition record without a `gsec2d_ptr`, such as a placement
template, declares no table classes. Unlabeled `S2D` definitions after it use
the classes of the last labelled section before it.

The same labelled section-definition form may occur inside a complete bounded
`AllFeatur` feature row. The containing row identifies the saved-section
history node. It does not replace the section-definition identifier or identify
the modeling operation that consumes the section. The definition body is
bounded by the end of that feature row; nested section tables and saved-result
records remain members of the definition.

`AllFeatur` edge-treatment rows are feature recipes. `strong_parents`, `geoms_affected`, `edgs_affected`, and `contours` contain compact-int identifiers for the current body; they are neither coordinate arrays nor global geometry counts. The first edge-treatment row supplies the labelled schema, and later round and chamfer rows replay that schema positionally.

The `SpecTopolRefs.edge_refs` array stores input edge references of a round
or chamfer. Its labelled field is `e0 00 edge_refs 00`, optionally followed
by `f1`, `f2`, or `f3`, then `f8 <count> f7 <array-class> fb e2`.
The first element starts with `f7 <element-class> <edge-id> 01`.
The second starts with `f1 f7 <array-class> e2 <edge-id> 01`; each remaining
element starts with `e2 <edge-id> 01`. An array with several elements ends
with `f3 f7 <reference>`. The next byte is `e1` or `e3`. Identifiers use
canonical compact or packed forms. Each edge identifier occurs once.
The labelled array establishes the class for positional arrays in the same
`AllFeatur` stream. Conflicting class declarations or several complete
arrays of that class in one feature row leave the input references unread.

A stored input reference selects an edge when its identifier resolves to
exactly one visible or historical `crv_array` row whose generator precedes
the selecting feature. The labelled first row of the array counts as well as
the positional rows after it. The native identifier accompanies the pick.
A historical row without a portable edge name retains a native pick within
its generating feature. A missing row, repeated row, or later generator
leaves the selection unread and charges `feature.blend-edges-unresolved`.
These input references take precedence over the boundary comparison below.
The `edgs_affected` roster names neighboring edges whose boundaries changed.
It remains native data in `creo:affected_edge_ids`, or in
`creo:replay_affected_edge_ids` for a replayed row, and supplies no round or
chamfer input selection.

The `contours` array stores before and after boundaries for each changed
face of one feature row. The first populated array can belong to any feature
kind. Its labelled form establishes the array classes for that `AllFeatur`
stream:

```text
e0 00 contours 00 [f2] f8 <face-count> f7 <C> fb e2
e0 01 p_srf 00 <surface-id>
e0 01 srf_id 00 <same-surface-id>
e0 00 removed 00 f8 <boundary-count> f7 <R> fb e2
    e0 01 edges 00 f8 <edge-count> <edge-ids...>
    e0 01 first_edge_id 00 <first-edge>
    e0 01 trv 00 <01 or f6>
    e0 01 prev_cntr_id 00 <contour-id or f6>
    e0 02 envlp 00 f9 02 02 <four scalar slots>
e0 00 inserted 00 [f2] f8 <boundary-count> f7 <I> fb e2
    f7 <B> <boundary>
```

`C`, `R`, and `I` identify the face-change, removed-boundary, and
inserted-boundary arrays. `B` identifies the boundary body. Class values
are local to the stream. A positional face array starts with
`f8 <face-count> f7 <C> fb e2 f7 <face-body-class>`. Later faces start
with `[f3 [f7 <C>]] e2 <surface-id> <same-surface-id>`.
A positional removed or inserted array is
`f8 <boundary-count> f7 <R or I> fb e2 f7 <B>`.
Its later boundaries start with `[f1 [f7 <R or I>]] e2`.
A populated inserted field can be introduced by `f2 f7 <I>` before
its array header. The boundary body is:

```text
[f8 <edge-count>] <edge-ids...> <first-edge> <01 or f6>
<contour-id or f6> <four scalar slots>
```

An omitted edge count repeats the last boundary edge count in that stream,
including across feature rows and across removed and inserted boundaries.
The repeated first edge is a member of that boundary. It is a separate
field and adds no edge use. The four envelope slots use the scalar framing
of §2.3, including bounded repeats of the preceding slot. One-byte constants
`0d..16` and `18` occupy one slot. Low-byte replacement forms `00..02`
store a constant selector and one through three replacement bytes. The
`19..4a` grouped forms, seven-byte DICT forms, and explicit `ea..ee` forms
retain their scalar extents. These bytes delimit the boundary; the comparison
leaves their coordinate meaning unread.

`e1` in a removed or inserted field is null. A labelled first face can
start with `inserted` while `removed` is absent. A positional inserted
field introduced by `f2 f7 <I>` can likewise follow the two surface ids
directly. When a face continuation `e2` or `f3 f7 <C> e2` immediately
follows its removed boundaries, its inserted field is null. These `f2`
and `f3` controls select the following field or face; they do not state
an empty counted boundary. The following named field or
`f4 04 f7 <next-field-class>` terminates the completed face array.
A missing count state, conflicting class declaration, repeated face id,
unsupported field, or incomplete array leaves the whole comparison unread.

When the stored input array is unread, the decoder makes this assumption:
an edge is replaced by the blend if it occurs in removed boundaries of
exactly two distinct faces, occurs in no inserted boundary, and no newly
inserted edge is shared by those same faces. A newly inserted edge is absent
from every removed boundary. A shortened neighbor has a new edge shared by
its two faces and fails the last condition. Several replaced edges can
satisfy the rule together. A seam used twice by one face counts as one face;
a closed edge can have a one-edge boundary. A null inserted field retains
the removed face's incidence for the comparison. The affected-edge roster
is a cross-check and supplies no candidate edges.

Each selection from this assumption charges one
`feature.blend-edges-inferred` note. Its edge ids require the same unique
earlier topology-row join as stored input references. A failed join or
absence of either readable source leaves the selection unread and charges
`feature.blend-edges-unresolved`. A complete comparison that omits a stored
input edge charges `feature.blend-edges-conflict`; the stored input array
still takes precedence. A comparison can name additional edges of a chain
without contradicting its stored seed references. The chain controls and
edge-to-dimension assignment remain open in DE-53.

Within an `AllFeatur` `lo_restore` body, named-record type-one fields
`direction` and `direction2` each contain one complete compact integer. They
belong to the loop-restoration edge records and are not section-sweep direction
or extent fields.

Named procedural-choice fields belong to their containing feature row. Complete compact integers, compact-integer arrays, entity references, empty alternatives, and fully decoded `f9` scalar arrays are operation parameters qualified by choice and field name. A repeated qualified field name denotes ordered occurrences of the same parameter slot. Incomplete scalar wrappers and undefined field bodies remain opaque.

Classes 913 and 914 store `geoms_affected` and `edgs_affected` as the first and second
affected-array schema positions. Each position has independent extent state
within one `AllFeatur` stream and schema class. `f8 <count>` replaces that position's current
extent; omission of `f8` reuses its preceding extent. Exactly that many compact
identifiers belong to the position before the next position begins. The first
row can carry the field labels; positional rows omit them without changing the
two positions. The positional pair begins after `f1 f7 42 <variant> 80 01 e3`,
where `<variant>` is `c8` or `d8`. Before an explicit second-position `f8`,
`f7 <canonical-reference>` identifies the replayed schema position and does
not belong to either identifier array. An omitted second-position extent also
omits that reference. The unanchored positional form ends the pair immediately
before `e1 e1 <row-id> e3 <suffix> <selector> <row-id> 00 e1 00 <tail>`.
`<suffix>` is either `e3` or `f7 <canonical-reference> e3`. The repeated compact
`row-id` values must agree. `<tail>` is either the `e3` compound close or an
`e1` null row-tail marker. The pair begins immediately after a compound
close, and its two stateful extents must consume the bytes up to that suffix
exactly.
An unanchored row can instead terminate two explicit affected arrays after
generated-surface and generated-edge arrays. In that form the final two
`f8 <count> <ids...>` arrays before the repeated-row suffix are
`geoms_affected` and `edgs_affected`. The arrays are adjacent, separated by
`f7 <reference>`, separated by `f0 f7 <reference>`, or separated by
`f1 f7 <reference> 01 e3 [f7 <reference>]`. The second array is followed
immediately by the repeated-row suffix, by `f1 f7 <reference>` and that
suffix, or by `f5 96 92 00` and that suffix. Earlier arrays in the row remain
generated-output tables. The exact trailing explicit-array form takes
precedence over inherited-extent probing for the same suffix. More than one
exact pair leaves the row opaque.

Repeated named affected-ID arrays for one feature and namespace are distinct
stored states. Their ordered identifier arrays must agree to supply a parent
set, generated output set, or round support set. For feature kinds other than
rounds and chamfers, this agreement also permits an affected-edge selection.
Conflicting arrays remain native operation parameters.

A class-914 equal-distance chamfer is represented by circular generated cone
surfaces with zero apex radius and a half-angle of pi/4. Each cone axis points
from its apex toward the affected support plane. The chamfer setback is the
smallest positive axial distance from each apex to an affected plane whose
normal is parallel to the cone axis. Every generated cone yields the same
setback. Only affected identifiers that resolve to model surface-plane
carriers participate in the support-plane set; other affected geometry
identifiers do not select support planes. Every recognized affected model
plane must have one unambiguous placement.
For feature kinds other than rounds and chamfers, an agreed
`edgs_affected` identifier selects the B-rep edge with the same
`crv_array` curve identifier when that edge is present in the transferred body.
When that global edge is absent, the unique `crv_array` topology row with the
same identifier selects the feature-local edge in the regenerated result of
the row's `feat_id` feature.
A roster can hold edges that the transferred body has beside edges that it does
not have. Each member then selects the feature-local edge of its unique
`crv_array` topology row, present in the body or not, and the roster is one
generated edge selection. The selection requires that every identifier occurs
once in the roster and in the topology rows, that each row's `feat_id` is a
model feature, and that the rows of that feature list the identifier. Without
that proof, a roster whose identifiers occur once and that has at least one edge
in the body is a partial edge selection: it keeps its source order, names each
member through its unique topology row when that row's `feat_id` feature
precedes the selecting feature, whether or not the body holds the edge, and
leaves each other member as a native pick of its identifier. A roster that has a
repeated identifier, or no edge in the body, stays a native selection. A
member with no topology row has no join to a model edge.
A picked edge with a decoded carrier holds
that carrier in `Picked.witness.curves`. A picked face of the transferred body
holds its decoded carrier in `Picked.witness.surface` and the axis of an
analytic carrier in `Picked.witness.direction`. The axis of a plane is the
outward normal of the face. Carrier geometry alone
does not establish input-state trim limits, points, or endpoints.
For those other feature kinds, the bodies containing the selected edges are
the feature's modified outputs.
In the legacy ASCII feature graph, the unique Sld_Features root owns direct
first_feat_ptr and next_feat_ptr feature nodes. A feature node has one scalar
id and one feat_type_ptr child with one scalar type. Type 913 selects a round
feature. The unique Sld_FullData root owns one complete dim_array. Each direct
dimension element with type = 8, dim_type = 3, and feat_id equal to the round
feature id owns one dim_dat_ptr child. Its unique scalar value real is the
design radius. A constant radius is admitted only when every matching value is
finite, positive, and bit-identical. A missing dimension row supplies no
radius witness; a malformed, non-positive, or differing matching set supplies
an unresolved radius.
In a binary part, the `FullMData` or `BasFullData` section stores the model
`dim_array` as `e0 00 dim_array 00`, an optional `f1`, `f3`, or `f4 04`
token, `f8 <count> f7 <class> fb`, and `<count>` slots. The array ends after
the last slot. Zero or more `f7 <class>` references precede a slot. A null slot
is `e1`. An element slot opens with `e3` and ends with the element's `symbol`
field. The slot index is the dimension identifier and the `i_val` of that
`symbol`. The first present element is the
prototype, which labels each field. The `BasFullData` prototype first stores
the `dtl_named_item` and `dtl_item` compounds and `name`:
`e0 00 dtl_named_item\0 e2 e0 00 dtl_item\0 e2 e0 0a name\0 <name>`, or
`e0 00 dtl_named_item\0 e2 f7 <class> e2 <name>` when an earlier record defines
the `dtl_item` class. The `FullMData` prototype starts at `type`. The prototype
then stores `e0 01 type\0 <type> e0 01 dim_type\0 <dim_type>
e0 01 feat_id\0 <feat_id> e0 01 attr_arr\0 f8 <n> <attributes>
e0 00 dim_dat_ptr\0 e3 e0 02 value\0 <value> e0 02 bck_value\0 <bck_value>`,
followed by the remaining fields. The prototype ends with
`e0 00 symbol\0`, an optional `f4 04` token,
`e2 e0 01 type\0 <symbol type> e0 01 text(i_val)\0 <i_val> f2`. An `f1`
framing byte can precede a prototype
value; the value starts after it. A later element is `e3`, an optional
`f7 <class>`, and the prototype fields without labels, framing bytes, or the
`attr_arr` count: `e2 e2 <name>` when the prototype stores `dtl_named_item`,
then `<type> <dim_type> <feat_id> <attributes> e3 <value> <bck_value>`, the
remaining fields, and `e2 <symbol type> <i_val>`. The first such `symbol`
whose `i_val` is the slot index ends the element; the next slot or the end of
the array follows it. The `attr_arr` of each element has the `<n>`
attributes that the prototype declares.
A dimension element has the null name `e1` and type `08`. `dim_type` is a
compact integer. `feat_id` is a compact integer, a canonical packed integer, or `f6`, the null
feature identifier. Each attribute is a compact integer, `c0..df XX YY`, or `eb`
followed by four big-endian bytes; `f5` is a one-byte attribute prefix, and
`e4` repeats the preceding attribute. `value` uses the frame-slot scalar lane
of §9.1. In this field, `0d` stores one quarter and `0e` stores one half.
The `00..02` low-byte replacement form also accepts selector `0e`, which
supplies the IEEE image of one half before its low bytes are replaced. `dim_type` `3` is a radius and `21` is an angle in degrees. The
`dim_array` holds the section dimensions of each sketched feature and its
feature-level dimensions. A dimension element with `dim_type` 3 and `feat_id`
equal to a round feature id states a design radius of that round. The legacy
constant-radius rule applies to the set of these elements.
`dim_type` `9` is the distance of a chamfer. One or several feature-owned
distance elements with bit-identical positive values state one constant
distance. The decoder reads that distance as the setback on both faces.
This is an assumption about the unread dimension scheme, charged as
`feature.chamfer-distance-assumed` (DE-40).
Two distance elements with different values state two setbacks. A distance
element followed by one `dim_type` `21` element below 180 states a setback and
the angle between the same face and the chamfer face. Slot order is value
order. No field that names the face of the first value is read (DE-40). The
decoder compares both assignments with the placed planes: for each input edge,
the two planes beside it and the chamfer plane give two setbacks and an angle.
The removed boundaries of the feature's `contours` array or the edge's
topology row name the two faces; if they differ, the faces are unread.
When exactly one assignment agrees at every input edge, its faces are the
reference faces. This is an assumption, charged as
`feature.chamfer-reference-inferred`. When a plane is unread, both
assignments agree at an edge, or one face would carry the first value at one
edge and the second at another, the two values transfer in slot order without a
reference face, charged as `feature.chamfer-reference-unread`. The same holds
when the chamfer plane crosses or contains one of the input edges: a chamfer
that closes a pocket also replaces edges that it does not cut. When every
input edge is measured and none agrees with either assignment, the size stays
unread. Any other set of elements leaves the size unread. Both cases charge
`feature.blend-size-unresolved`.
A round reads only its owned `dim_type` `3` elements and ignores its elements
of another kind. An unread value or unequal radii leaves its constant radius
unread and charges `feature.blend-size-unresolved`.
Stored constant radii and distances take precedence over measurements of
the finished body. An unread or conflicting stored size has no measured
replacement. Length values use the model length unit and scale to
millimetres with the feature's other lengths.
The complete visible crv_array rows whose feat_id equals the round feature id
are its result-edge identities only when every crv_id is unique. An absent or
ambiguous row set does not select edges.
Positional replay geometry and edge arrays use the same agreement rule,
including empty arrays; an empty and a nonempty state conflict.

For a class-913 cylindrical slot fillet, the first two `geoms_affected`
identifiers are the axial cap planes. The remaining identifiers are tangent
support faces. The constant fillet radius is half the perpendicular gap between
parallel support planes. Multiple parallel support pairs define one constant
radius only when all nonzero gaps have the same magnitude. When every generated
cylinder carrier is placed, their common positive radius independently defines
the constant fillet radius. Differing positive radii across generated carriers
do not define one constant radius. They do not identify a variable-radius law. A feature can contain
multiple round sets, and a generated carrier radius does not identify a round
leg value or a governing station.

A variable round law belongs to one `PRO_E_RNDCH_SET` within
`PRO_E_RNDCH_SETS`. Its `PRO_E_RNDCH_SHAPE_OPTIONS` is
`PRO_ROUND_TYPE_VARIABLE` (`2`). Its ordered `PRO_E_RNDCH_RADII` entries bind
`PRO_E_STD_POINT_COLLECTION_APPL` to radius legs. Each `PRO_E_RNDCH_LEG_TYPE`
selects a value leg (`1`) with `PRO_E_RNDCH_LEG_VALUE`, or a through-point leg
(`2`) with edge and point references. An independent conic also has a second
leg. A through-curve set uses shape option `16` and a driving curve collection.
Generated carrier radii cannot substitute for these set and station fields.
When every surface row generated by the round is type `26`, every row must
carry a complete tagged radius trailer. Their normalized `radius2` values are
the rolling-ball radii of the toroidal patches and define one constant fillet
radius only when all values agree.
When those rows have no tagged radius trailers, a uniquely associated named
torus prototype supplies the rolling-ball-radius candidate from `radius2`.
Each generated row can prove that candidate by replaying it exactly as the
final scalar in its terminal scalar frame. A complete terminal outline also
proves it when exactly one of the three corresponding endpoint-coordinate
deltas equals the candidate.
The untagged five-coordinate envelope is an independent radius proof. With
coordinates `[a1,a2,b0,b1,b2]`, it requires `a1 = b0`; the two remaining
endpoint deltas, under exactly one coordinate ordering, must equal
`2*(radius1+radius2)` and `radius2`. The split four-coordinate form applies the
same two-delta rule to its leading and trailing coordinate pairs. Every
generated row must satisfy the exact replay, outline, or envelope proof against
the same prototype radii. The candidate then defines the constant fillet
radius.
An owned round set may mix type-24 cylinder rows and type-26 torus rows. When
every row carries its complete family-specific radius form, the type-24 rolling
radius and type-26 `radius2` values form one common radius set. The round is
constant-radius only when every value is positive and equal.
Two linearly independent parallel support pairs with the same gap locate the
cylinder axis at the intersection of their midplanes. Intersecting those
midplanes with either axial cap plane fixes the carrier origin. Every support
plane must be parallel to the axis and tangent at the common radius. The
construction transfers a carrier only when the feature has exactly one
unplaced materialized cylinder row and every support plane satisfies these
constraints.

An `AllFeatur` feature row starts at section-body offset zero, immediately
after the section's `#<name>\n` header, or immediately after an `e3` compound
close. Its leading canonical compact feature identifier is followed by a
two-byte row header. The row-header bytes are retained but are not a fixed
allowlist for row discovery. Both opening bytes of `e3 f6` lie within the
first 16 bytes after the feature identifier and after that row header.
The complete following `<compact-class> e1` can extend beyond this search
window but must finish within the actual row. The compact integer is the root `FeatDefs`
schema class for that feature. A candidate without this complete prefix is
not a row. A candidate cannot borrow its schema marker or class field from
the next row. A row ends immediately before the next candidate satisfying the
same boundary and prefix rules with a different feature-identifier/schema-
class pair, or at the section end. Within one stream, a feature identifier
and root schema class pair identifies one row; a later candidate with the
same pair does not create a separate boundary. A feature identifier and
row-shaped bytes inside an existing row do not create a boundary.

A feature that the model-feature namespaces do not list, such as the internal
sketch of another feature, also has a row in the stream. Its head ends the row
before it, so its tables and identifiers do not belong to that row. The row has
the head described for datum-table discovery, and its feature identifier can have
the packed form `c0..df XX YY`. The row can hold a saved section. It states no model feature.

The root schema class dispatches the row to its operation-definition grammar.
Class 916 is a subtractive section-sweep definition and class 917 is an
additive section-sweep definition; their feature form and recipes discriminate linear
extrusion from rotation. Class 911 is a hole definition, class 913 is a round definition,
class 914 is a chamfer definition, class 923 is a datum-plane definition, and
class 926 is a saved section. In a DEPDB recipe prefix, the root schema class
performs the same dispatch. Class 979 with the exact model-reference name
`PRT_CSYS_DEF` is the default part coordinate-system feature. A uniquely owned
definition with one complete `local_sys` stores the coordinate-system x, y,
and z axes in its first, second, and third triples and the model-space origin
in its final triple. The three normalized axes must be pairwise orthogonal and
right-handed. Other class-979 frames remain unresolved.

The labelled feature-row schema stores the ten procedural choice fields in
order from `blend_choice` through `misc_choice`. Each field ends at the next
choice header. `misc_choice` ends at the following `assoc_type` named-record
header; `assoc_type` and later row fields are not part of the misc-choice
payload.

A class-926 row containing one section definition is the history node for that
planar sketch. The contained definition identifier selects the neutral sketch
and the row identifier remains the history feature identifier. The section's
modeling owner remains independent. A definition without this unique
containment join uses a definition-scoped sketch history node.

Every byte-bounded `AllFeatur` row denotes a history feature independently of
whether the feature owns a materialized surface row. A recognized root schema
class selects its neutral operation type. Other root schema classes retain a
native operation with the schema class as a typed source property unless an
independent stored operation name selects a defined family. Rows sharing one
feature identifier but carrying conflicting root schema classes retain the
conflicting classes as source properties. Those classes do not select a
neutral operation family; an independent stored operation name can still do
so.

The row's leading entity-reference identifier occupies a row-local numeric
namespace that can collide with model-feature identifiers. A materialized
surface whose `feat_id` equals the row identifier establishes ownership.
An identifier in `parent_feats` establishes ownership because that table uses
model-feature identifiers. Without either structural join, a `MdlStatus` or
`DEPDB_DATA` operation state establishes ownership only when its root class or
defined operation family agrees with the row's root class, or when the row
class is outside the defined operation-class set. An `MdlRefInfo`
feature-name entry after the class reference `f7 71` establishes
ownership for a section row, or for a datum-plane row when the stored name is
`Datum Plane id <feature-id>`, `Bezugsebene ID <feature-id>`, or
`DTM<decimal-ordinal>`. The exact `PRT_CSYS_DEF` name establishes ownership of
a class-979 coordinate-system row. A `FeatDefsDtm` row of table class 923, 926,
or 931 (§8.13) establishes ownership of a row with the same feature identifier
and the same class. An `ActEntity` group head (§8.13) establishes ownership of
a class-979 row when its first entity has type 18, of a class-931 row when it
has type 1, and of a class-926 row when it has type 11. A class-949 datum curve
row owns what its sketch holds, so type 41, 1, or 11 establishes its ownership.
Such a datum feature needs no stored name. Numeric equality alone does not establish
ownership.

Each `DEPDB_DATA` recipe row ends with its canonical `f7` recipe binding. Its
body begins at the section boundary or immediately after the preceding recipe
binding. Multiple bindings in one persistence section define independent
feature rows.

A mixed generated-entity table opens as
`f8 <count> f7 <table-class> fb e3`. The first entry can begin with
`f7 <entry-class>`; table and entry schema-class identifiers vary by schema
stream. A first counted prototype stores that prefixed class, its identifier,
and its body without repeating the class after the identifier. Positional
entries store their identifier and repeated class. Exactly `count` entries
follow. An entry normally ends at `e3`. A final class-200 entry with one-byte
body `00` or `01` can end immediately before the `f2 f7` separator that opens
the following table's inherited-class prefix.

When a section-sweep feature has one `dtm_id_tab` entry equal to its
`gsec3d_ptr.sketch_plane_entity_id`, generated-table entry classes 204 and 203
in the first two positions identify its section and opposite cap face uses.
When both identifiers materialize as plane surfaces owned by the feature,
complete, distinct, parallel equations make the class-204 plane the
section-plane equation; the class-203 plane is the opposite sweep cap.

A section that another record places does not have to have the class-204 cap on
its plane: an extrusion on both sides of its section has one cap on each side.
The caps are in model coordinates, so the signed distance of the class-204 cap from the `gsec3d`
section origin along the section normal, together with the extent, gives the
interval of the extrusion about the section plane. The distance comes from the
stored envelope of the cap when that is constant along the travel, and otherwise
from its plane equation. When the section plane is outside both caps, the start
of the extrusion is unstated, and the solid still lies between the caps. When the
section has no placement, or its normal is not parallel to the travel, the pair
states direction and extent only.

When the class-204 start face is absent, the class-203 end cap can settle
the travel of a stored blind or symmetric extrusion. Its complete plane
envelope must have exactly one constant model coordinate. Exactly one
section transform must belong to the feature, and its normal must be
parallel to that coordinate axis. The absolute distance from section origin
to end-cap station must equal the stored blind depth or half the stored
symmetric total. The signed displacement selects the travel. An available
start-cap envelope must lie at the section origin for a blind sweep or at
the opposite half-depth station for a symmetric sweep. A missing or
conflicting end station supplies no direction. A direction that the generated
faces state stays when they state no length, or when their length equals the
stored depth. A different length withdraws it. This geometric rule supplies
no default relation between native sense flags and a reconstructed normal.

A material creation recipe and its stored feature class must agree: `prot`
requires class 917, and `cut` requires class 916. A present current modeling
row must agree with that material class. An incompatible creation recipe does
not define the current feature's form, Boolean effect, or regeneration parent.
Current parent tables and prototype references define independent dependencies.
The creation record retains its stored recipe, class, and previous-feature
identifier as history.

The section-sweep recipe determines its Boolean effect independently of the
localized operation-family display name. A `prot` recipe joins an established
preceding body and creates a new body when no preceding modeled body exists. A
`cut` recipe removes material. A sweep whose generated topology already forms
an independent body has new-body semantics. Prior material exists only after
an unsuppressed feature has a body output or an unsuppressed earlier sweep has
new-body semantics. A hole,
round, chamfer, or joining sweep without a body output does not establish a
body for subsequent Boolean classification. A feature of root schema class 923,
926, 931, 949, or 979 is reference geometry and establishes no body, also when
its definition is unread. Any other feature with an unread operation can have
made a body, so a `prot` sweep after it joins. An import, a thicken, and a flat
sheet wall can have made a body also when their body output is unread. The same
holds for a sweep whose Boolean effect is unread, unless its class is 916, which
removes material. A class-942 sheet extrusion makes a quilt. It establishes no
body for a `prot` sweep, also when its sheet body is an output.

A geometry generator with neither a row nor an operation has no stored place
in the history. When no other feature before a `prot` sweep can have made a
body and the identifier of every such generator is greater than that of the
sweep, the sweep creates a new body. Assumption: a generator with a greater
identifier follows the sweep. This path charges
`creo/feature.first-body-assumed`. A generator with a smaller identifier can
have made a body.

In a class-916 or class-917 positional feature row, feature form `1` selects a
linear section sweep and feature form `2` selects a rotational section sweep.
Feature form `4` selects a sweep of one section along a path when every row of
the feature states it and no linear or rotational recipe is stored. The DEPDB
and `MdlStatus` name record of such a sweep has the recipe name `featvarswp`
for both classes. A name record with another recipe name or another class leaves
the operation native. Without a name record the form alone is assumed to state
the sweep, with `creo/feature.sweep-form-assumed`.

The section of a path sweep is the one section definition that the feature owns.
A definition with the label `data(subft_crvedge_chn)` and with no segment table
and no trim-entity table stores the curve chain of the sweep and is not a
section. The section is assumed to stay constant along the path, with
`creo/feature.sweep-section-constant-assumed`: `featvarswp` does not separate a
constant section from a variable one (`SP-38`).

The path of a path sweep is assumed to be the sketch curves that the one entry of
type `3` with search keys in its reference list names, with
`creo/feature.sweep-path-inferred`. The entry names another feature, which owns
one section definition, and each curve has one class-`533` entry in the entity
table of that feature. The path is the section entities of these curves, in the
order in which their segment rows share end points; the rows of lines, arcs, and
bounded curves state both. When there is more than one
curve and a curve states no end points, the path is the sketch if its complete
segment table draws no other curve that is not construction. The path is unread
when the sketch draws such a curve, when a curve names a point or no segment
row, or when the curves do not make one open or closed path. An unread path
reports `creo/feature.sweep-path-unresolved`.

A path sweep whose one generated-entity table holds an entry of class `204` and
an entry of class `203` has a cap at both ends. It is assumed to make a solid,
with `creo/feature.sweep-solid-inferred`. Otherwise its body form is unread. The
orientation of the section along the path is unread.

The linear row's positional `param_choice_ptr` body begins after
`83 df f6 e3`. Its first three integer words are `blend_choice`,
`depth_choice`, and `angle_choice`. With zero blend and angle words, the depth
word selects these modes:

| Depth word | Start and termination |
| --- | --- |
| `c4 10 00` (`0x00041000`) | Profile-plane start and one blind depth |
| `eb 10 00 10 00` (`0x10001000`) | Profile-plane origin and symmetric total depth |
| `d0 10 00` (`0x00101000`) | Profile-plane start and through all target bodies |

The magnitude of a blind or symmetric depth is the positive value of the
feature's unique `dim_array` element with `dim_type = 62` and matching
`feat_id`. Other dimension types do not select a depth. A missing, unread,
nonpositive, or duplicate depth element leaves the magnitude unread. A
through-all choice does not use a depth magnitude. These choices retain the
construction's termination when later features trim its generated faces.
An unrecognized depth word, including `c4 08 00`, leaves the start and
termination unread and retains the source words and dimension records.
The decoder reports `feature.extrude-extent-unresolved` for an unread
termination. Direction and start losses apply independently.

The rotational row's `param_choice_ptr` body begins after
`83 df f6 e3` and stores the choices in the labelled prototype order. The
`angle_choice` lane contains a termination-mode bit mask. For this lane,
`ea` introduces three big-endian mask bytes and `eb` introduces four.
`ea 44 00 00` is `FROM_NONE | TO_ANGLE`; `eb 20 04 00 00` is
`FROM_NONE | SYMMETRIC`. Neither mode states an angle magnitude. The inactive
`depth_choice` zero is not an angular extent. The angle value is the model
angular dimension of the feature: the `dim_array` element whose `dim_type` is
`21` and whose `feat_id` is the feature identifier. A `FROM_NONE | TO_ANGLE`
mode whose feature has exactly one such dimension, with value 360, is a
complete 360-degree revolution; its direction does not change the swept
region. A one-sided angle below 360 also requires the standard direction. Its
magnitude is the dimension value and transfers while the axis is unread,
because the sense of the axis fixes the direction of the angle. A
symmetric angle has half the value on each side. Two-sided angles require both
side values. A reference mode requires its typed reference and placement.
Standard direction is separate from the mode. The same mode inside a bounded
DEPDB rotational definition does not gain a magnitude from its recipe or
repetition. A neutral angular extent beside a resolved axis requires
complete, agreeing owned magnitude/reference and direction states. State order does not select one
termination over another.
For a complete full-turn revolution, every `srf_array` row whose `feat_id`
selects the feature must transfer to one carrier before generated carriers can
define the revolution axis. Cylinder, cone, and torus carriers contribute their
axis lines; plane carriers contribute their normal directions; sphere carriers
contribute their centers but no direction. All contributed lines must be
coaxial, all plane normals must be parallel to them, and every sphere center
must lie on the common line. The common unoriented line is the revolution axis.
Its origin is the point on the line nearest the model origin, and its direction
is sign-canonicalized by the first nonzero component. A partial angular extent
does not use this unoriented-axis reconstruction.

When a class-911 hole owns exactly two complete outline-backed plane rows, their
stored order is the entry and termination order. The planes are parallel.
Projecting the second origin minus the first origin onto the first unit normal
gives the signed geometric span; its magnitude is the measured hole depth and its sign
orients the hole axis from the entry plane toward the termination plane. The
first plane row is the hole's native placement-face selection.
Reading that geometric span as a blind design depth is an assumption and
charges `feature.hole-depth-computed` only when no stored depth supplies the
value and no through-all choice replaces the extent. A depth reconstructed
from cylinder/cone boundaries uses the same assumption. A stored drilled-hole
depth does not charge this note. A numeric depth adjusted to the stored start
charges the computed-depth note when the adjustment changes its value.
When that surface is a transferred B-rep face, the surface identifier selects
the face with the same native identifier.

In a class-911 feature, `feat_type_ptr.form` identifies the broad construction form: `1` is straight or extruded and `2` is sketched or revolved. This field does not select a plain, counterbored, or countersunk entry. Counterbore and countersink additions have separate semantics. A counterbore entry joins the bore to a larger coaxial entry cylinder through a planar annular shoulder. A countersink entry joins the bore to a larger coaxial entry radius through a conical annulus. A conical drill point at the bottom does not establish an entry countersink. The profile and transition must belong to the same feature and entry; missing placement or topology leaves the detailed form unresolved.

A class-911 simple-hole generated table has four entries in the order entry
plane, termination plane, first cylinder use, and second cylinder use. Both
plane outlines store diagonal corners of the same axis-normal square. The
midpoint of either square is on the hole axis; half either in-plane span is the
hole radius. The two squares have equal nonzero in-plane spans and equal radial
midpoints. Both cylinder uses share this carrier. Layouts with additional
entries do not use this simple-hole rule. The midpoint of the entry square is
the neutral hole position, twice the square half-span is its diameter, and the
four-entry form is a simple cylindrical hole.
For a blind simple hole, the termination plane is its flat bottom. The vector from the entry
plane to the termination plane states the drilling sense. Design projection
states one resolved direction when every placement has a drilling direction
and all normalized directions agree. The direction of a compact simple hole is
assumed, as stated with its table below. An unoriented axis or conflicting
directions leave the common direction unread. The native bore-axis option
retains each placement. Position and direction constructions retain unread
inputs until the defining references are read. A hole with unread construction
inputs or an unread target remains partial. The target is selected at input
and unread until a record names its body.

In a straight class-911 row (`feat_type_ptr.form = 1`), the parameter-choice
body starts with `83 df f6 e3`. The sequence `00 d0 10 00 00` that follows
selects inactive blend and through-all depth. The parameter-choice prefix is unique in the bounded row head. All owned
class-911 rows must agree. This choice states a through-all extent and leaves the bottom absent;
the measured cylinder span remains geometric context only. Other choice
productions remain unread.

In the paired-replay form of a class-911 table-class-29 generated table, an
adjacent class-204 and class-203 pair opens a replay run of the contiguous
class-200 entries that follow it. The next class-204 entry or the next
non-class-200 entry closes the run. Exactly two runs contain materialized
surfaces. These two materialization runs have the same nonzero source roster
and pair entries by source identifier. Additional replay runs contain only
rowless topology uses. Reuse of a source identifier in those topology runs
does not add an entry to its materialization pair. An optional source-zero
entry is rowless and occurs at most once. An entry without a source identifier
is also rowless. Neither form participates in the paired source roster.

A cylindrical stepped entry has two source section entities whose paired
materialization entries are both cylinder rows and one other source whose pair
contains one materialized plane row and one rowless face use. The paired
cylinder rows are the two patches of each cylindrical step. The plane is an
axis-normal step support. A complete local-system frame on that plane stores a
point on the hole axis as its origin, and its normal supplies the unoriented
hole axis. The frame alone does not assign the entry position, drilling
direction, or step depth. When the feature generates no conical surface, this
structure selects counterbore form independently of whether both cylinder
carriers and the counterbore dimensions are evaluable.

A split-patch class-29 counterbore table has exactly five unique materialized
surface rows owned by the feature: four cylinders and one plane. Its
materialized class-200 entries cover that complete surface set exactly. The
cylinders form exactly two groups of two by nonzero source section entity;
the plane has a distinct nonzero source section entity and one rowless
class-200 companion for that source. At least one adjacent class-204 and
class-203 pair is wholly rowless. This layout selects the same counterbore
form as the paired-replay layout; dimensions, carriers, entry position, and
direction still require their independent proofs.

In the recognized class-911 outer definition-entry form, the compact current
feature key belongs to the containing entry. It is distinct from the optional
`feat_id / ref_model_info` replay-source reference before an `S2D` definition.
A copied replay can retain an older source feature while its current entry key
names a different history feature. Neither the `S2D` name nor a parallel table
ordinal identifies that current owner. A per-feature dimension selection must
first own the complete outer entry and its unique eligible definition; equal
envelopes or equal dimension tuples elsewhere do not establish that identity.
Ordinary positive entry headers and an array's declared count alone do not
establish the complete compound-entry boundary grammar.

A class-911 table-class-29 simple-drilled recipe has one paired source that
materializes two cone rows, one paired source that materializes two cylinder
rows, and either two or three other paired sources that each contain two
rowless face uses. Every source in the materialization roster has one of these
forms. A complete three-row class-911 external-ID-2 dimension table assigns
external ID `0` to the bore radius, ID `1` to the included drill-point angle,
and ID `2` to the blind depth. IDs `0` and `2` have
dimension type `2` and use the model's native length system. Target model
length conversion is separate. ID `1` has dimension type `10` and radian units. The bore radius is positive, the depth is nonzero, and the
included angle is strictly between zero and π. The neutral bore diameter is
twice the stored radius. The depth magnitude is the blind length; its sign is
an orientation state and does not change that length. Only a table with these
exact three row signatures participates in the external-ID-2 family. Other
three-row layouts are independent template families.

The recipe with exactly two rowless source pairs selects the external-ID-2
depth family. The recipe with exactly three rowless source pairs selects the
external-ID-4 depth family. The external-ID-4 family assigns ID `0` to the bore
radius, ID `1` to the included drill-point angle, and ID `4` to the blind
depth. Its types, units, value invariants, and neutral conversions are the same
as the external-ID-2 family. A different rowless-pair count does not define a
simple-drilled recipe.

Each materialized cylinder row in this recipe has a type-24 compound-close
parameter record. A bare `18` control shell uses separator `11`; a wrapped
`00 15 19` control shell uses separator `18`. After the shell come one
first-directrix scalar parameter, the separator, a second parameter, and six
first-directrix coordinate scalars in XYZ order. The coordinates are two
envelope corners. One `f7 <reference-id>` and one compound close may follow;
an explicit reference followed by a compound close ends the corner packet
before any following analytic-frame or replay record. Without that close,
the corner packet ends at the parameter-body boundary. The shell and separator are not scalar
fields. Normalize the two endpoint
values on each axis independently. When the two cylinder rows have equal
normalized intervals on an axis, their common nonzero interval length is a
candidate span. When one normalized interval ends where the other starts, the
nonzero length of their union is a candidate span. When the intervals share
exactly one lower or upper bound, the nonzero difference between their other
bounds is a candidate span. A dimension tuple matches the generated cylinders
when its bore diameter and blind-depth magnitude match candidate spans on two
distinct axes.

When the blind depth is the unique common span on one axis, the two remaining
axes define the bore cross-section only if one has a common diameter span and
the other has two adjacent intervals whose union has the same diameter. The
two raw corner pairs have the same signed depth delta. Their first axial
coordinate is the hole entry coordinate, the radial union midpoint is the hole
axis position, and the sign of the depth delta is the hole direction.

A one-sided cylinder-patch pair shares exactly one normalized bound on a radial
axis. Its two non-shared bounds differ by the bore diameter. The midpoint of
those non-shared bounds is the hole-axis coordinate on that radial axis. The
other radial axis has one common span equal to the bore diameter and supplies
its midpoint. The blind depth remains the unique common axial span, and the two
raw corner pairs have the same signed depth delta. Their first axial coordinate
and signed delta supply the hole entry coordinate and direction as in the
complementary form. Pairs whose non-shared bounds do not differ by the bore
diameter do not supply placement.

A clipped radial cylinder-patch pair has the blind depth as its unique common
axial span, one adjacent-union radial span equal to the bore diameter, and one
common nonzero radial span that is not the bore diameter. Its two corresponding
cone rows each have a compound-close parameter body with exactly seven scalar
tokens. In generated order, the final three cone tokens equal the corresponding
cylinder envelope's second radial coordinates and first axial coordinate. The
cone coordinate on the clipped radial axis must be equal in both rows. That
coordinate is the missing hole-axis coordinate. The adjacent-union midpoint is
the other radial coordinate. The first axial coordinate and the common signed
axial delta supply the entry coordinate and direction. This cross-record form
does not make other cone terminal triples model-space origins.

A keyed class-911 definition array begins
`e0 00 feat_defs_911 00 [f2 | f4 <int>] f8 <count> f7 <class> fb e3 f7 03`.
It ends at the next `e0 00 feat_defs_` field. Its distinct keys are feature
identifiers, and the number of entries equals `count`. The first entry starts
with its head; each later entry starts with `e3` and its head. A head is
`<key> f6 02 <group> [f7 <class>] e3`. The group is `e1`, or
`e3 [f7 <class>] <id> <kind> <header> e1`.

The head is followed by twelve scalar slots in model units. The first nine
are a matrix by rows whose columns are the axes x, y and z. The last three
are the origin. Slots use the member-frame scalar lane of §9.1 and its bounded
repeat tokens. The three axes are unit vectors perpendicular to each other.
`f6 00` follows the frame. The placement-instruction array is
`[f7 <class>] f8 <count> f7 <class> fb e3 [f7 <member>]`.

Each instruction starts with `type value dim_id ref_id geometry1 geometry2`,
then two member operands, three or four integer attributes, and a null (`f6`)
or array-valued line-information field. The attribute count is constant in an
entry. A line-information array begins
`f8 <count> f7 <class> fb e3 [f7 <member>]`; its class is constant across the
instructions that have one. Later instructions start after `e3`. Identifiers,
counts and types use compact integers, including `c0..df XX YY`. An identifier
operand is an integer, `f6` for null, or `f5 <int>` for a reserved value.
Instruction values use the frame scalar lane with `0d` for 0.25 and `0e` for
0.5. A following `f2 f7 <class> f8 <count> f7 <same-class> fb e3` array bounds
the instruction list. Its contents remain unread for placement. All declared
instructions must be read, including those whose values do not place the hole.
An incomplete instruction list or repeated placement instruction leaves the
entry unread. Duplicate entry keys leave the array unread.

| Placement instruction | Value read for placement |
|---|---|
| 5104 | Bore diameter; zero for a sketched hole. |
| 5528 | Presence of a drill point. |
| 5538 | Positive profile length. |

Without instruction 5538, the origin is the start and +z is the drilling
direction. An entry with instruction 5528 and without 5538 is
unread. With instruction 5538, +y points out of the bore and the origin
lies at the profile end. With instruction 5528, that origin is one bore radius
along +x from the axis; subtract half the positive diameter along x to reach
the axis. Without 5528, the origin is already on the axis. Add the profile
length along +y to obtain the start. The drilling direction is −y. The profile
length is a placement input here; it supplies no hole depth by itself.

A stored placement fills a missing position. It replaces a generated placement
only when both axes are the same line, independent of sense. It then supplies
the stored drilling sense without `feature.hole-direction-assumed`. A different
axis keeps the generated placement and records `feature.hole-placement-conflict`.
When the generated placement is directed and has another start, its entry face is
not the start face and is left out. The depth of that bore then goes from the
stored start to the far end of the generated bore, along the stored sense. A
bore that lies behind the stored start leaves no depth. An operand that is left
out records `feature.hole-start-operands-unread`. A depth, an entry face or a
counterbore without a generated start stays as it is.
Apply this placement only to a feature in the model with current visible
surface rows and an admitted feature state. Geometry carriers and bodies keep
their existing construction.

The current class-911 outer-entry key selects the dimensional table. The
admitted array header is `e0 00 feat_defs_911 00 f4 06 f8 <stored-value>
f7 <class> fb e3 f7 03 <current-key> f6 02`. In this dimensional-table form, the stored array value is not an
explicit count of ordinary keyed entries. An ordinary entry begins
`e3 <current-key> f6 02` after the complete footer
`e3 00 00 e2 00 18 e5 e2 18 18 18`, with optional `f4 05` between the footer
and the next entry. Every syntactically valid short entry head delimits the
preceding entry, including a head whose preceding footer is not admitted.
An admitted entry has exactly one complete footer before that next head.
The current key must equal the class-911 feature identifier in the selected
`AllFeatur` stream. The bounded generated-entity table belongs to that feature
row. One `AllFeatur` stream and one `FeatDefs` section establish this scope;
multiple streams or sections do not select one by order.

The entry must contain exactly one complete physical three-row dimensional
table of its recipe-selected family. Its `S2D` start, table header, and all
required dimension field images lie within the same entry. Repeated views of
one physical table are one table. The optional internal
`feat_id / ref_model_info` reference is replay provenance and does not select
the current owner. A file-wide class-911 pool, equal values, an `S2D` name,
or an entry ordinal supplies no owner. Cylinder-envelope agreement checks
the selected table; it does not select the owner. A dimensional-table binding
does not assign the coordinate frame of a placement record.

A missing, invalid, multiply selected, or unowned table leaves the
dimension-derived values unresolved. Corner intervals establish dimensional
spans. A directed corner placement lies on the independently bound cylinder
axis. The paired cone envelopes must meet the same end of the shared cylinder
axial interval and extend outside it. The opposite cylinder end is the entry;
the direction points toward the cone shoulder. Envelope storage order does
not select this direction. A cone packet uses the cylinder control form or
`18 e4 11 <parameter>` / `00 15 19 18 e4 <parameter>` before its six corner
coordinates. Independent materialized geometry retains its separate proof.
Each complete positional cylinder frame on the paired cylinder rows must have
the dimension-assigned bore radius. The available frames must define one
coaxial line; origins may differ only along that line and axis signs may differ.
One available frame is sufficient because the recipe binds both rows to one
cylinder source. This carrier supplies an unoriented hole-axis placement. It
does not supply the hole entry position or drilling direction.
The dimension tuple alone does not assign the hole axis, entry position,
placement face, or depth-to-tip state. When the independently owned blind
depth equals the paired cylinder's proved axial span, that depth ends at the
cylindrical shoulder. The conical drill point contributes the additional
positive axial extension `radius / tan(included_angle / 2)`. A neutral angled
bottom may then set `depth_to_tip = false`; the angle and owned cylinder span
must both be established. Missing cylinder envelopes, a non-unique axial
span, or a depth mismatch supplies no Shoulder/Tip selector.
Unsourced class-200 entries are admitted only when they are rowless
non-surface entities; they do not create source section entity groups.
When a feature owns multiple table-class-29 tables, exactly one table must have
the simple-drilled recipe. Zero or multiple matching tables do not select it.

A hole is read from its carriers when all of the following hold. The feature
has the simple-drilled recipe and no complete dimension tuple. It has no
compact or solved simple-hole geometry and is not a counterbore. Every surface
in the recipe table has a solved cylinder or cone carrier. The feature owns
exactly two cylinder rows and exactly two cone rows, each id appearing once.
The two cylinders have equal radius and one axis line. The two cones have
stored radius zero, ratio one, equal half angles strictly between zero and a
right angle, axes parallel to the cylinder axis, and one shared apex that lies
on the cylinder axis line.

Each cylinder has type-0 circular boundaries on planes whose normal is the
circle axis and which contain the circle center; each such circle has the
cylinder radius to within `1e-9`. Both cylinders must give exactly one plane
with the same plane row, the same center, and parallel axes. Several edges of
one cylinder on one plane are accepted only when their circle centers are
equal. The circle on that plane, whose center lies on the cylinder axis line
and whose axis is parallel to it, gives the entry position and placement face.
Each cylinder also has exactly one type-0 edge to a cone row, counted across
both cones. The circle of that edge has the cylinder radius, and the circles
of the two cylinders share one center on the cylinder axis; this circle shared
with the cones gives the shoulder. The direction runs from the entry center to
the shoulder center, and the distance between them is the depth to the
shoulder. The apex lies beyond the shoulder center on that direction at
`radius / tan(half_angle)`. The bore diameter is twice the cylinder radius and
the included drill-point angle is twice the cone half angle. Any other
combination supplies no hole.

An instantiated class-911 positional definition inherits schema identifier
`911` from its preceding `feat_defs_911` template. Its complete four-row
dimension table assigns external ID `0` to the bore radius, ID `1` to the
placement distance, ID `2` to the counterbore depth, and ID `3` to the
counterbore radius. IDs `0`, `1`, and `3` have dimension type `2`; ID `2` has
dimension type `1`. Bore and counterbore diameters are twice their stored
radii. A replay supplies neutral hole dimensions only when its ID-3 radius
equals a generated larger-cylinder radius for that hole and all matching
replays agree.

Counterbore dimension selection first uses the unique class-911 section whose
owner is the hole, including an owner supplied by a positive join. Schema
identity and owner identity are separate. A section owned by another hole
cannot supply the tuple. Multiple owned sections leave the selection unread. An unbound geometric
selection in `FeatDefs` is restricted to the current keyed definition entry.
An unread entry bound leaves that selection unread. When the entry holds no
class-911 dimension table, or the file has no `FeatDefs` section, every section without
an owner can supply the tuple, and only when the generated geometry proves it.
An unowned positional section can name its model dimension slots in the
`dim_id_tab` array after the complete order table. The last order row stores
external ID, internal ID and bitmask, followed by optional `f6`, `f2` or `f3`,
class reference `f7 <id>`, optional zero, and `f8 <count> <slot IDs>`.
The next attribute starts with `eb`. All slot IDs are distinct. Each slot
selects one `dim_array` element from `FullMData` or `BasFullData`. A complete
section table has distinct increasing external IDs. The list pairs with the
stored dimension-row order, including gaps in external IDs. Its listed
elements belong to one feature, and their magnitudes equal the row values
or, for a radius row of type 2, twice the row values. A type-10 angular row
matches an angular model element after conversion from radians to degrees. This join supplies that
feature's section only when one section matches. A conflicting owner or value
leaves the join unread and excludes the section from unbound selection. Sections with no positive owner retain the existing
geometric tuple-selection rules below.

For a unique owned counterbore section, a complete four-row table with types
`[1, 2, 2, 2]` and external IDs `[0, 1, 2, 3]` can supply an assumed hole
length. The radii must satisfy the counterbore tuple rules. Exactly one
relation per dimension, of type 0 and sign 1, binds dimension 0 and dimension 3 to distinct point pairs with exactly one common point. The
magnitude of row 3 must exceed the counterbore depth and cover the measured
wall span from the reconciled stored start within the length tolerance. Reading row 3 as the hole length is an
assumption and charges `feature.hole-length-inferred`. A failed condition
retains measured depth with `feature.hole-depth-computed`; a stored through-all
choice takes precedence over both numeric paths.

A complete five-row envelope-bound counterbore table assigns external ID `0`
to the counterbore depth, ID `1` to the bore radius, ID `2` to the included
drill-point angle, ID `3` to the counterbore radius, and ID `4` to the placement
distance. A four-row table either omits ID `2` and retains IDs `0`, `1`, `3`,
and `4`, or shifts the last two fields down so that ID `2` is the counterbore
radius and ID `3` is the placement distance. Linear rows have millimetre units.
The depth has dimension type `1`; radii and placement distances have dimension
type `2`. The included angle has dimension type `10` and radian units. The
depth is nonzero. Its magnitude is the counterbore depth, and its sign is an
orientation state. Both radii are positive, the counterbore radius is larger
than the bore radius, and a present included angle is strictly between zero and
π.

Each of the two cylinder source groups has two type-24 terminal corner
envelopes. One group has the bore diameter as a candidate span on exactly two
axes. The other has the counterbore diameter on exactly two axes and the
counterbore depth on the remaining axis. Candidate spans are common spans,
adjacent-union spans, and one-sided non-shared-bound differences. When both
groups have complete envelopes, the source assignment must be unique. When
exactly one group has complete envelopes, it must match exactly one of these
two roles. Exactly one class-29 entity table contains materialized source-bound
cylinders. Additional class-29 tables without materialized source-bound
cylinders do not participate. Tables whose dimensions do not match the
available patch spans do not participate, and all participating tables supply
one equal diameter and depth tuple. Placement distance does not participate in
this envelope binding.

When neither cylinder source group supplies complete terminal corner envelopes,
every complete four-row or five-row class-911 table must have this exact
dimension signature and must supply one equal diameter and depth tuple. A
different complete four-row or five-row layout prevents this unbound replay
selection. This fallback applies only after the paired generated-surface recipe
identifies counterbore form.

The same terminal envelopes supply directed placement when each assigned
source has its diameter on exactly two axes through common or adjacent-union
spans. The remaining axis has one common nonzero interval in each source. The
counterbore interval length equals the counterbore depth. Both sources have the
same axial axis and equal radial centers, and their axial intervals are exactly
adjacent. The outer counterbore bound is the entry position. The direction is
from that bound through the counterbore interval into the bore interval. The
union of the two axial intervals is the full blind extent. This envelope form
does not identify a placement face.

When both source groups provide complete terminal corner envelopes, the unique
dimension and placement join also constructs the four source cylinder carriers
when no source geometry has already been admitted for those rows. The source
group assigned to the bore receives half the bore diameter as its radius. The
other group receives half the counterbore diameter. Every carrier uses the
counterbore entry point as its origin and the directed envelope axis as its
axis. Its reference direction is the positive model-coordinate direction of
the first radial axis in the validated envelope layout. A partial, conflicting,
or ambiguous source observation does not use this construction.

A counterbore-form hole with a complete bound dimensional tuple has a resolved
counterbore entry; otherwise the identified counterbore form remains
unresolved. The two source-entity cylinder pairs are coaxial. The pair whose
materialized carrier radius equals the dimension-assigned counterbore radius
uses the counterbore cylinder; the other pair uses the same origin, axis, and
reference direction with the dimension-assigned bore radius. When both patches
of the counterbore cylinder have the same complete carrier, that carrier
supplies the hole's unoriented axis placement. This carrier derivation does not
assign an axial trim, entry position, or hole direction.
When both patches of each cylinder pair have type-0 circular boundaries on
axis-normal planes, a cylinder with one such circle gives that circle. A
cylinder with two such circles meets the shoulder plane in one of them. Both
cylinders have one circle each, or both have two; a mix supplies none. The
shoulder plane is the one plane on which both cylinders have a circle. The
shoulder circles of the two cylinders coincide, and the distance from the other
counterbore circle to that center equals the dimension-assigned counterbore
depth. Each of these two comparisons holds to within `1e-9` times the largest
of one, the absolute coordinates involved, and the counterbore depth. The two
equal counterbore-radius circles off the shoulder plane define the counterbore
entry and the two equal bore-radius circles off the shoulder plane define the
bore exit. A cylinder with another number of circles supplies no entry or exit.
The counterbore circle center is the entry position. The normalized
vector from the counterbore center to the bore center is the hole direction,
and the center distance is the full blind span. The circles must have their
dimension-assigned radii, their axes must be parallel to the span, and the
counterbore depth must not exceed the full span.

A cylinder patch may end with two scalar coordinate pairs separated by
`00 0c 98`, followed by orientation scalar `-1`. The pairs are opposite
corners of an axis-normal rectangle. Two cylinder rows from the same feature
that each meet the same plane through a type-0 topology edge define one
carrier when their rectangles share one complete span, meet exactly on the
other span, and their union is a nonzero square. The plane normal is the
cylinder axis, the plane origin fixes its axial coordinate, the square
midpoint fixes its radial center, and half the square span is the radius. The
two rows are complementary patches of that carrier.

A compact class-911 simple-hole table has class `29`. Its exact four-entry form
has class-204 and class-203 topology entries, a rowless class-200 entry whose
source section entity is zero, and a materialized class-200 entry with no source
section entity. The class-200 entries are the bottom and hole side,
respectively. The side uniquely names an owned cylinder row. The topology pair
is either wholly rowless or has exactly one entry that names an owned plane row.
An extended form has the same adjacent class-204, class-203 topology pair and
can retain other non-materialized regeneration states. Exactly one topology
pair in the extended form contains one owned plane row and one rowless entry.
The cylinder and optional plane are the only materialized surfaces, and the
bottom and side are the unique class-200 entries with their respective source
states. In both forms, the ordered table identifiers equal the entry
identifiers. This structure establishes the simple cylindrical form
independently of whether the cylinder parameters are evaluable. A complete
positional cylinder frame supplies the stored hole-axis position, axis, blind
length, and diameter. The table does not identify a placement face. When no agreeing keyed
definition placement is read, the design projection assumes that the cylinder
axis sign is the drilling sense and records `feature.hole-direction-assumed`.

A class-917 circular section sweep uses the same four-entry order: first cap
plane, second cap plane, first cylinder use, and second cylinder use. The cap
planes are distinct and parallel. A complete cap outline whose two in-plane
spans are equal and nonzero is the circle's axis-normal bounding square. Its
midpoint lies on the cylinder axis and half either span is the radius. When both
cap outlines are complete, their radial midpoints and radii agree. One complete
cap outline is sufficient because the second placed cap plane fixes the sweep
direction and axial span independently. Both cylinder uses share this carrier.
A cap whose edge rows bound another face and not the cylinder is blended; its
outline states the shrunken cap and does not supply the cylinder radius.
The two-cap table has entry classes `204, 203, 200, 200`; the two cap entries
and the source-less cylinder entry are materialized table surfaces, while the
source-bearing profile entry is non-surface. Each cap plane has one
unambiguous placed equation from its outline or positional frame; conflicting
equations do not establish the cap. The materialized cylinder entry is the
single neutral carrier for both generated cylinder uses.
The source identifier of the non-surface profile entry selects the section
entity with that external identifier. The section owner and entity identity
must each be unique. A complete saved circle joined through its unique
`order_table` row is a closed one-entity profile when the two cap planes and
cylinder are unique rows owned by the same feature. Competing materialized
generated tables or duplicate generated identifiers do not select a profile.
The owning feature definition selects the emitted section sketch when that
sketch has a resolved profile chain and otherwise retains the native circular
profile reference. When the feature definition is absent or does not match the
table's section identifier, the profile remains unresolved without discarding
the independently defined direction and blind extent. The ordered cap planes
define the neutral extrusion direction and blind extent. A
`Protrusion` has join semantics when an earlier modeling feature establishes a
body and new-body semantics when its evaluated topology forms an independent
body.

A two-cap table can also retain the states of entities that the section no
longer holds. It has class `29`, the two source-less cap entries of classes
`204` and `203`, and then class-`200` entries in which exactly one has no
source. That entry is the materialized cylinder, and both caps are
materialized planes. Every other class-`200` entry is non-surface and names a
source. When the `segtab` table is complete and exactly one of those sources
is a `segtab` or `order_table` external identifier of the section, and that
entity is a circle, it is the closed one-entity profile of the sweep. A source
that the section does not hold selects no profile entity. The cylinder itself
names no source, so this profile is inferred by elimination. The decoder
reports `creo/feature.sweep-profile-inferred`.

A blind class-917 circular section sweep instead has four entries with classes
`204, 203, 200, 200`. The first two entries are the cap uses. Exactly one cap
use is rowless and exactly one is materialized; the materialized cap is a plane
and the rowless cap is its non-surface counterpart. The class order does not
select which cap is materialized. The third entry is the source-profile entity
and the fourth is one cylinder use. The source-profile entry carries its
section entity identifier; the cylinder entry does not. The materialized cap
plane's complete square outline fixes the cylinder axis, radial center, and
radius. A type-20127 zero-offset placement instruction fixes the section at the
parallel standard datum; the materialized cap then fixes the blind trimming
extent. The resolved section profile, section normal, and cap offset define the
same neutral blind extrusion operation as the two-cap form.

A typed schema row that owns a materialized `srf_array` row is an active construction feature. The root schema class supplies its operation family independently of an `MdlStatus` operation name.

Every bounded `feat_defs_<id>` body transfers byte-for-byte to the Creo native
`feature_definitions` arena as
`creo:featdefs:feature_definition#<id>`. A model feature with exactly one owned
definition references that record through `native_ref`; ambiguous ownership
does not produce a reference. An unlabeled positional definition has no
record-name identifier; until an exact owner join supplies one, its native
record identity is `creo:featdefs:feature_definition#offset:<offset>`. An exact
owner join supplies the owning feature identifier when no other definition
has that number as its identifier or as its owning feature identifier.
Each definition also states its ordinary section-segment and dimension row
counts. Its uniquely joined section profiles state the sketch identity, owner
feature identifier, and section normal.

Feature-definition `local_sys f9 04 03` and `transf f9 04 03` bodies use the
twelve-slot local-system language. `18 e5` expands to `[0, 1, 0]`; `18 10`,
`18 e4`, `18 e6`, bare `10`, and terminal bare `18` each occupy one zero slot.
A frame is numeric only when this language consumes the complete bounded body
as twelve slots.
When four slots precede `18 e5`, the token expands to `[0, 0, 1, 0, 0]`. This
rank-two form completes the zero local-y triple and supplies the local-z unit
direction.
The section-location frame also admits a compact identity rotation with a
zero origin. Its axes are the model X, Y, and Z axes. This interpretation
belongs to the section-location field; it does not select an interpretation
of a placement record or another frame owner.
The section-location frame also admits a compact rotation body (§3.4) whose
columns form any right-handed signed basis. Column zero is the section x axis,
column one is the section y axis, and column two is the section normal; a
left-handed basis states no frame. The twelve-slot local system of this frame
is the x axis, the y axis, the normal, and the origin. The body
`0f 18 e6 0f 18 10 18 e6` is the x axis `[1, 0, 0]`, the y axis `[0, 0, -1]`,
the normal `[0, 1, 0]`, and the origin `[0, 0, 0]`.
A section-location body outside these forms is twelve §9.1 `frame_scalar`
slots with `e4..e6` repeat runs: a row-major matrix and then the origin. Its
columns are the same x axis, y axis, and normal. They must form a right-handed
orthonormal basis within `1e-9`. This form states directions that are not
parallel to a model axis. The twelve-slot language can also consume such a
body. If it then gives a different complete right-handed frame, the body
states no frame.
The four consecutive triples are the local x axis, local y axis, local z axis,
and origin. A frame belongs to the record that encloses it. The
`place_rec_ptr` placement record opens with its own `local_sys` field. The
section-location `local_sys` of `gsec2d_ptr` follows the section's
`p_saved_result` and precedes its `rigid_data` record, with an optional
`entities_to_hide` array between the two fields; it maps
section coordinates into the model. When a definition contains exactly one
complete section-location `local_sys`, its local z axis and origin define the
section-plane equation. A `transf` field in the enclosing feature's placement
array does not compete with the section-location field when the complete array
states no type-20 copy row. One type-20 row in the definition's own `trf_arr`
arrays moves the section location as stated below for a copy. More than one
such row, or an array that cannot be read, keeps the copy placement unresolved,
also when the array has no `transf` field. A placement record nested inside the same
schema record has its own owner and does not veto that section field.
A placement-record frame or a frame of another owner
does not define the section location, and it is not a substitute when the
section-location frame is absent or incomplete. A zero-length local
z axis does not define a plane. Three stored right-handed orthonormal axes and
a finite origin define the complete section-to-model frame. This frame already
includes placement flips. A stored section frame takes
precedence over a reconstructed frame. Two complete stored frames must agree
in origin, both axes, and normal within relative tolerance `1e-9`. Competing
section-location fields, a contradictory datum plane equation, or disagreement
with the complete chart of the named hidden plane leaves the section unplaced.
A compact rotation that states an invalid basis or incomplete origin keeps that
refusal; the same body is not retried as a support-triple frame.

A section that names a datum plane can use the uniquely owned definition of
that plane. The datum owner comes from the active datum row or from its
`dtm_id_tab` joined to a class-923 feature. The definition's one complete
`local_sys` supplies the stored origin,
x direction, and normal. The y direction follows the frame convention
`y = normal × x`. All directions must form an orthonormal frame. A section
location and a datum definition that both state frames must agree. A plane
equation or an envelope point box alone supplies neither the section origin
nor its in-plane turn. The placement and the copy transform of the enclosing
feature apply as the next paragraphs state. The loss `section.frame-unresolved` identifies a refused
section and the missing or contradictory frame fields.

An enclosing positional feature record stores its identifier, model fields
`f6 02`, a null or member-type-49 group record, and a placement body closed
by `f6 00`. The transform array follows it. It is the first array whose opening
row states a type, a key, an index, and a transform. A row of type 20 (`14`) in
that array marks a copy; the same bytes outside the array do not. The section
replays that follow a feature share its placement until the next feature record
or the next `feat_id` with `ref_model_info`.
The placement body `P` and the transform `M` of the type-20 row hold a
row-major matrix and then an origin, as the section location `L` does. The
matrix of `P` or `M` can be a reflection. The section location of a copy holds
the frame of the source section, and `M` moves it into the model:

- The origin of the copied section is `M` applied to the origin of `L`.
- Its x axis and y axis are the linear part of `M` applied to those of `L`.
- Its normal is the cross product of the two moved axes. Under a reflection it
  is opposite to the moved normal of `L`.

`P` states the result a second time. Its columns are the moved x axis, y axis,
and normal. Its origin is the moved origin, or a point on the moved normal
through that origin when the feature starts off the sketch plane; the sketch
keeps the origin that `M` and `L` give. `P` must agree in both axes, in the
moved normal, and in the in-plane origin within relative tolerance `1e-9`. A
placement that disagrees leaves the section unplaced. For a copy, the same
holds for an unreadable `P`, an array with an unreadable row or more than one
type-20 row, and an absent section location. The hidden plane that
the section names is the plane of the source section: its chart agrees with `L`,
before `M` moves it.

A labelled feature definition states the same three frames by name: `P` is
`place_rec_ptr.local_sys`, `M` is the type-20 row of `trf_arr`, and `L` is the
section-location `local_sys`. The same rule applies. A definition with no
`place_rec_ptr.local_sys`, or with more than one, leaves the copy unplaced.

A positional feature record can also name the feature that it copies. The record
ends at the model fields `f6 02` of the next feature record that are followed by
`e1` or `e3`. `e3 c0 ab cd` opens its source reference: `e1` is a null
reference, and `e3 [f7 <class>] <feature id> e1 00 00` or
`e3 e0 01 feat_id 00 <feature id> e0 00 ref_model_info 00 e1` names the source. A
type-98 instruction `[f7 <class>] 62 18 f6 f6 <geometry id> <second> 00 00 01 00`
names the geometry of the mirror plane. `<second>` is a geometry identifier or
`f6`. A record with more than one source reference states no source, and a record
with more than one type-98 instruction states no plane.

`M` places a copy relative to the first feature of a chain of copies. The map
from the named source to the copy is therefore `R = M(copy) · M(source)⁻¹`, where
`M(source)` is the identity when the source has no type-20 row. When only a
labelled definition of the source holds a type-20 row, `M(source)` is unread. A
copy is a mirror of its source when `R` is a pure reflection within `1e-9`: its
matrix is `I − 2nnᵀ` and its shift is parallel to `n`. The mirror plane has the
normal `n` and goes through half that shift. A rotation, a translation, or a
reflection with a shift along its plane is no mirror, and the step keeps its own
operation.

The step of a mirror names the step of the source and the feature of the one
`ActDatums` plane with the named geometry identifier. The plane can be parallel
to a model plane or tilted. These conditions apply:

- The step of the source is before the step of the copy.
- The datum plane, where it is read, is the plane of `R`. Without a read datum
  plane, or when its step is not before the copy, the step keeps the plane of
  `R`, its plane reference stays unread, and
  `feature.mirror-plane-reference-unread` reports it.
- The plane faces of the copy are the images of the plane faces of the source.
  When both features have a complete envelope for each plane face and `R` keeps
  the coordinate axes, each reflected box must equal one box of the copy.

Equal records of one copied feature count once. A mirrored copy that fails a
condition, names a plane but no source, has records that differ, or has an
unread transform keeps its own operation with `feature.mirror-copy-unread`. A
copied sketch, a copied datum, and a copy without faces keep their own steps
without a loss.

No read field states that the copy is dependent on its source. An independent
copy can have the same faces, so faces that agree do not state it either. Each
mirror step is therefore an assumption: the copy follows its source and keeps its
shape. `feature.mirror-copy-assumed` reports it (`SP-4500`).

A section with neither a placement header nor a labelled section location also
shares the placement of its enclosing feature. When that feature is not a copy,
`P` must agree with `L` by the same rule, and `L` is the section frame.

A nameless section location follows a class reference `f7 <ref>` or a compound
byte `e2`. Both forms need the four successor fields. An `e2` that is the
second byte of a class reference is not a compound byte. Two such records in
one definition compete and leave the section unplaced.

A rank-two local system supplies an in-plane reference equation through
its origin when its local-x and local-z axes are nonzero and perpendicular.

A class-923 feature with exactly one owned plane row defines that datum plane
when the row's neutral carrier has a resolved model-space origin, normal, and
in-plane reference direction. Multiple owned plane rows leave the datum
unresolved even when only one carrier is currently transferable.
When both the placed neutral carrier and the unique transferred model-space
plane carrier exist for that row, their plane equations must agree. A duplicate
transferred carrier, a transferred non-plane carrier, or a disagreement leaves
the datum unresolved.
A class-923 feature with no owned plane row instead uses its uniquely owned
definition's unique complete `local_sys` when the stored local x and z axes are
nonzero and perpendicular. The local z axis is the datum normal, the local x
axis is its in-plane reference direction, and the stored origin is the datum
origin. Incomplete sibling `local_sys` fields do not compete with the complete
frame.
A class-923 feature that no rule above places uses its unique owned plane row
of the `NovisGeom` namespace when the complete counted row stores one admitted
frame and an agreeing envelope. Named and positional frames use the
construction-plane rules below. A separately decoded prototype frame must
state the same plane. A zero outline with a frame origin outside its plane
leaves placement unresolved. A `parent_table` with the `creo:parents` option
names parent features; its datum placement instructions remain unread.
A class-923 feature that states no plane by these rules carries the loss
`feature.datum-plane-unplaced`.

For a linear section sweep, generated plane carriers parallel to the section normal bound the sweep axially. Their signed offsets are measured from the section origin along the section normal. The extreme nonzero offset on one side defines a blind extrusion from offset zero to that offset; its sign determines the sweep direction. Extreme offsets on opposite sides define a two-sided extrusion. Equal magnitudes select the symmetric form with total length equal to the sum of the magnitudes. Interior axis-normal planes do not shorten the sweep. A plane row of the feature that has no placed plane can be a cap, so the rectilinear family then states no extent. When the frames of the generated arc cylinders and the cap planes state different lengths, the frames define the extent, and the disagreement is reported. When the ordered cap planes and the axes of those cylinders state opposite directions, the caps define the direction and the extent, and the disagreement is reported: a later feature that trims a cylinder can leave its axis running either way. When no complete section transform or ordered cap equations are available, a rectilinear plane-family carrier chart uses the uniquely owned `gsec3d_ptr` record with a resolved sketch-plane identifier. Its start-cap `orient` reversal is the parity of set `plane_flip` and set section `flip`; each field independently negates the sketch normal. `flip_flag` and the feature Boolean operation do not select cap polarity. Without that section flag witness, the direction and extent remain unresolved. The section-definition identifier is the profile reference; it denotes a neutral sketch profile only when the sketch contains a resolved profile chain. The first resolved section sweep in feature-definition order forms the base body. Feature-definition order is increasing absolute byte offset of the bounded definition record, not current operation-state order. A material feature enters this resolved sweep order only when exactly one section transform joins exactly one bounded definition; a duplicate or missing join cannot select the base body. A later sweep requires its Boolean operation before it can be committed as an independent body. A section-sweep definition is solid when its evaluated closed-profile topology produces a solid body. An absent evaluated body does not define a nonsolid sweep.
One or more uniquely decoded positional cylinder frames joined from section arcs
to same-feature generated cylinder rows independently define a blind extent when
their axes, positive lengths, and section-plane origins agree. Generated arc
rows without a decoded frame do not compete with those direct witnesses.
Duplicate parameter rows for any joined cylinder reject the construction.
A class-916 or class-917 section sweep with one complete section transform and
parallel generated cap-plane equations can support linear carrier reconstruction
without an admitted procedural family. This geometric construction does not
select the authored history operation: the generic classes and material labels
do not distinguish extrusion from rotation. An admitted rotational recipe excludes
that linear carrier route; only an admitted current family selects the generic
history definition.
In a table-class `29` linear section sweep, a source-less class-`204` entry is
the start cap and a source-less class-`203` entry is the end cap when each is
unique and every remaining entry is class `200` with a populated source section
entity. Both cap identifiers must be materialized by the table and resolve to
unique same-feature plane rows. Parallel placed cap equations define a blind
extent: their absolute normal separation is the length, and their ordered
signed separation is the direction.
For a NURBS side-carrier span without a resolved section frame, a unique
class-`29` table can also identify the end-cap plane when the start and end
caps each have one same-feature plane row, including a nonvisible row. The
table must name a source-linked side; an unlinked class-`200` side must name
one same-feature extrusion row. The end cap selects which end of the carrier
span is the end of travel. Conflicting cap and carrier evidence leaves this
carrier inference unresolved.
An ordered class-`29` sweep table or four-entry class-`79` circular cut table
can retain either cap in the nonvisible surface namespace. Its first two
entries are source-less class-`204` and class-`203` plane uses, followed by
class-`200` side uses including at least one source-linked use. In a class-`79`
table the sole unlinked side is an owned cylinder; an unlinked class-`29`
side is an owned cylinder or extrusion. Unique same-feature cap rows with
complete standard envelopes, one common held axis, and matching transverse
corners define the ordered direction and distance. A later feature can trim a
retained cap, so that the transverse corners of the two caps differ. The cap
stations still define the direction and distance when a source-linked
nonvisible plane side lies inside both cap envelopes and reaches both
stations. Without such a side, a class-`29` side that lies inside the caps
proves only the direction. Another proof of the extent must then agree with
that direction: a span that starts on the section plane and runs the other way
is not the extent. When these retained cap
uses are present, an unlinked visible cylinder alone does not establish the
original sweep extent.
When a class-`29` table has one linked side and one unlinked cylinder, the
start envelope may also be paired with a trimmed end envelope. The end-plane
frame and cylinder axis must agree with the start cap normal; the cylinder
starts on that cap, fits its circular bounds, and ends no farther than the
end plane. The ordered cap stations then determine the sweep distance.
Once an admitted recipe establishes linear extrusion, missing placement,
ordered cap equations, or the rectilinear section-flag witness leave its
direction and extent unresolved. A history feature identified only by
`Protrusion` or `Cut` remains Native instead. A uniquely owned section definition can still supply
the native profile reference independently of that history classification. That
reference resolves to the neutral sketch when the sketch contains a resolved
profile chain; competing definitions leave the profile unresolved.
Within the generating feature, a complete plane `local_sys` supplies the cap
support point and normal. A held-coordinate outline for the same surface takes
precedence.

For a rotational section sweep, the unique nondegenerate section line whose
two solved endpoints have `u = 0` is the revolution axis. Applying the section
frame to its endpoints establishes the model-space axis origin and direction.
A full rotation of a NURBS directrix is an exact tensor-product NURBS surface.
Its angular direction has degree two, nine poles at successive 45-degree
positions, weights alternating `1` and `sqrt(2)/2`, four quarter-turn spans,
and doubled internal quarter-turn knots. Its directrix direction retains the
directrix degree, knots, poles, and weights.

Evaluating one closed line/arc/interpolation-spline profile through a full turn
produces one face per oriented profile entity. A profile vertex off the
revolution axis produces
one closed circular edge with one seam vertex; the preceding and following
faces form its two radial uses. A profile vertex on the axis collapses and
produces no edge. Each face has one singleton loop for each off-axis endpoint.
With the material to the left of the directed profile, the loop at the start of
an entity leaves the section plane against the section normal, and the loop at
its end leaves along it. The edge of a profile vertex turns about the
revolution axis, so the sense of its coedges depends on the side of the axis
that the profile lies on and on the direction of the profile.
Planar, cylindrical, conical, spherical, and toroidal faces use their analytic
parameterizations. Boundary pcurves traverse one full azimuth at constant
axial, polar, or tube parameter; a planar boundary is an exact rational
quadratic circle. A spindle-torus boundary retains the signed ring branch, so
a negative ring shifts azimuth by π instead of reflecting the trim. Face sense
is the analytic carrier normal aligned to the outward side of the oriented
section profile. An interpolation-spline profile entity produces a NURBS side
face. Its directrix direction retains the oriented spline degree, intrinsic
knot domain, poles, weights, and periodic flag; its angular direction is the
exact full-turn quadratic construction defined above. Each spline endpoint
boundary is a constant-`u` pcurve from `v = 0` through `v = 2π`, with `u`
equal to that endpoint's intrinsic spline parameter. Its face sense uses the
evaluated directrix tangent and the oriented profile area.

A complete positional pcurve row stores endpoint A and endpoint B in each of
the two adjacent face parameter frames. A uniquely identified labeled
`crv_pnt_arr` prototype joined to one labeled curve-topology record provides
the same two endpoint pairs and adjacent face identities. The endpoint pair
belonging to one face forms a straight pcurve when mapping the pair through
that face surface yields the coedge endpoints in exactly one order. That order
is the pcurve direction and its parameter interval is `[0, 1]`. Agreeing
positional and labeled forms define one pcurve. Distinct matching paths, or a
pair that matches neither endpoint order or both orders, do not define a
pcurve.
Mapping a linear pcurve through a planar face chart defines an exact model-space
line carrier. A linear pcurve with constant `u` through a cylindrical or
conical face chart defines an exact generator line. Every positional and
labeled path for that curve which maps through a placed face chart must produce
the same ordered model-space endpoint pair and the same analytic carrier.
When these carriers agree only within the precision of the stored samples, the
path of a planar face gives the carrier. The stored angle of a curved face has
an error that grows with the radius.
A constant-`v` cylindrical path defines a circle. A constant-`v` conical path
defines a circle for equal radial scales and an ellipse for unequal radial
scales. Constant-`u` spherical paths define meridian circles and constant-`v`
paths define latitude circles. Constant-`u` toroidal paths define tube circles
and constant-`v` paths define ring circles; a negative ring radius reverses the
reference direction. If any evaluable adjacent face path is not one of these
analytic forms, the pcurve does not define an analytic model-space carrier.
A two-sample constant-`u` path on a uniquely placed cylinder also defines
an infinite generator beside an opaque cap chart. Its zero axial station
fixes a point on the line, and the cylinder axis fixes its direction.
The nonzero axial image does not define the finite endpoint or trim interval.
The zero station also locates one endpoint. The stored per-side direction
flags bind it to its half-edge vertex orbit. That point must agree with
existing fixed points and incident analytic carriers. It supplies no value
for the opposite endpoint. This evidence does not complete the opaque chart.
Mapping endpoint A and endpoint B through every evaluable adjacent face chart
must produce the same ordered model-space pair. For one topological vertex
orbit, the common point among the unordered mapped endpoint pairs of at least
two incident curves is its model-space point when exactly one point remains.
A unique orbit point selects the opposite endpoint of every incident
pcurve-backed edge and propagates through the connected endpoint component.
A candidate point must also lie on every independently placed analytic curve
carrier incident to that vertex orbit.
A pair of nonparallel incident model-space line carriers also defines a vertex
candidate when their closest points coincide. Every intersecting line pair in
the orbit must produce that same point, and the point must lie on every other
incident analytic carrier.
An incident line and analytic conic contribute their finite model-space
intersection set. A tangent contributes one candidate and a secant contributes
two. Two analytic conics in transverse planes contribute the candidates on
their common plane-intersection line. Two coplanar analytic conics contribute
their common real roots, up to four candidates. Coincident conics do not define
a finite domain. The orbit transfers only when the incident-carrier and
mapped-pcurve constraints reduce every candidate domain to one agreeing point.
A carrier-derived point for the same orbit must agree with that point. An
empty endpoint domain withholds every dependent point in the component.
An edge transfers independently when both endpoint vertex orbits are solved;
face and loop transfer still requires every edge of the complete boundary.

An exact non-periodic NURBS curve produced by a complete tabulated-extrusion
boundary or shared-generator join supplies an unordered endpoint pair by
evaluating its intrinsic parameter-domain limits. Those points constrain the
two endpoint orbits of its topology edge. Periodic NURBS and NURBS carriers
from other constructions supply no endpoint pair through this rule.

When a native edge has no pcurve candidate on a solved planar face, an exact
line, circle, ellipse, parabola, hyperbola, or NURBS carrier lying in that plane
projects into the plane chart. For plane origin `O`, unit `u` axis `U`, unit
normal `N`, and `V = N × U`, model point `P` maps to
`(dot(P - O, U), dot(P - O, V))`. Directions use the same two dot products.
This affine projection preserves analytic parameters and NURBS degree, knots,
weights, periodicity, and edge parameter interval. Every analytic carrier
frame and every NURBS control point must lie in the plane. A present native
pcurve candidate remains authoritative; failure to reconcile it does not fall
back to a derived projection.

When a native circular or elliptical edge is a constant-`v` parallel of a
solved cylinder, cone, sphere, or torus, has the surface's local ring radii,
and has no native pcurve candidate, its pcurve is affine in the edge's angle
parameter. Cylinders, spheres, and tori require equal conic radii. A cone
parallel's major radius is the absolute local cone radius and its minor radius
is that radius times the positive cone ratio. The pcurve `u` origin is the
signed phase from the surface reference direction to the conic reference
direction, and its `u` direction is `+1` or `-1` according to the two frames'
handedness. Cylinder and cone `v` is the conic center's axial displacement from
the surface origin. Sphere `v` is the canonical polar angle
`atan2(axial_displacement, conic_radius)`. A torus parallel requires exactly
one signed ring-radius solution and uses its tube polar angle. A negative cone
or torus ring radius adds a half-turn phase and reverses the surface's
azimuthal tangent before handedness is applied. The pcurve retains the edge
parameter interval. Off-axis centers, unequal local radii, apex or pole points,
nonpositive cone ratios, ambiguous torus branches, and misaligned frames do not
define this pcurve.

A partial stored cylinder domain selects a circular edge interval when the
circle has the same axis line and radius, both endpoint heights agree and
lie inside the axial limits, both endpoint angles have unique lifts inside
the angular limits, and the angular midpoint maps onto the circle. The edge
endpoints and the angular midpoint lie on the circle within the same
position-relative tolerance used to match the cylinder frame and radius
(`1e-9` times the larger of the circle radius, coordinate magnitudes, and
`1.0`). All incident partial domains select the same directed arc. A
full-turn domain leaves arc selection to the boundary chart. The edge starts
at angle zero in its oriented circle frame and ends at the selected positive
angular span. An agreeing native endpoint pair witnesses the complete
projected circle pcurve with that interval.

Two partial cylinder domains define a shared straight generator when their
axis lines and radii agree, exactly one angular boundary of each domain
contains both edge vertices, and the domains lie on opposite sides of that
boundary. A direct eight-slot endpoint chart or a counted
two-row chart supplies two complete parameter paths. At least one path has
exactly constant `u` and distinct axial endpoints. Each full path stays inside
its stored domain, maps to the same ordered vertex pair, and has angular
travel within the angular tolerance and radius-scaled positional tolerance.
The constant-`u` path fixes the line origin and the cylinder axis fixes its
direction. The oriented edge interval spans its two vertices.
A type-`1` boundary curve of a hole follows the same rule, but both of its
paths can vary within the angular tolerance. The first path then fixes the
line origin.

A complete plane chart maps solved boundary vertices to cap parameters.
For a two-circle loop, these parameters match both proved circle intervals,
the two segments meet in traversal order, and all vertices lie in the cap
plane. Each present native endpoint path agrees with the projected endpoint
pair in either orientation. Two antipodal endpoints, two half-turn intervals,
and opposite arc midpoints define one complete circular boundary.

A planar cap with one strictly convex polygon and disjoint circular holes
has one exterior loop. Its polygon edges have line carriers. Each circular
hole has two distinct circle edges with the same center, radius, and axis
line. Their chart endpoints are antipodal. When either edge has a stored circle
interval, both edges have complete intervals whose endpoints match the chart
endpoints. Each interval spans pi, and their interval midpoints lie on opposite
halves. A cap loop projected from solved vertices requires this complete
interval proof. Each closed disk
lies strictly inside every polygon edge, and each pair of disks is strictly
separate. The polygon precedes its interior loops.

When a native circular edge with no native pcurve candidate is a sphere or
torus meridian, its plane contains the surface axis. A sphere meridian is a
great circle centered at the sphere center. Its oriented plane normal and the
sphere axis fix the constant-`u` radial direction. A torus meridian is centered
one major radius from the torus center in the equatorial plane and has the
minor radius; its center fixes the constant-`u` radial direction. The signed
phase from that radial direction toward the surface axis fixes the pcurve `v`
origin, and circle-frame handedness fixes a `v` direction of `+1` or `-1`.
This affine pcurve retains the circle's native angle parameter and the edge
parameter interval, including a full sphere meridian through both poles. An
edge interval that passes a sphere pole gives one pcurve for each part between
the poles, in coedge order. Beyond a pole, the constant `u` changes by pi and
the `v` direction reverses, so that `v` stays from `-pi/2` to `pi/2`. A
displaced center, unequal radius, or misaligned meridian plane does not define
this pcurve.

When a native line with no native pcurve candidate is a constant-`u`
generator of a solved cylinder or positive-ratio cone, its line origin fixes
the surface azimuth and axial `v`. Cone azimuth is recovered by dividing the
two radial frame components by the signed local major and minor radii; the
normalized components must lie on the unit circle. Its direction must be a
nonzero scalar multiple of the surface derivative
`axis + tan(half_angle) * (cos(u) * x_axis + ratio * sin(u) * y_axis)`; the
cylinder derivative uses zero radial slope and unit ratio. The scalar multiple
is the pcurve `v` direction, so the affine pcurve preserves the 3D line
parameter and edge parameter interval. Lines off the surface or skew to the
generator derivative do not define this pcurve.

A NURBS curve has intrinsic domain
`[knots[degree], knots[control_point_count]]`. A native edge on a nonperiodic
higher-degree curve uses that complete domain when its two solved vertices
uniquely match the curve evaluations at the two domain bounds. Each nonzero
knot span of a degree-one NURBS with positive weights is a rational line
segment. For geometric segment fraction `a`, endpoint weights `w0` and `w1`,
and local knot fraction `l`, inversion is
`l = a w0 / (w1(1 - a) + a w0)`. A solved vertex defines a bounded degree-one
edge parameter only when this inversion and curve reevaluation produce exactly
one parameter across all spans. A matching constant span or repeated model
point is ambiguous. The two unique endpoint parameters define the increasing
edge interval. A positive-weight periodic NURBS used only by one-edge closed
native loops uses its complete intrinsic domain when both domain bounds
evaluate to the seam vertex and no native pcurve candidate is present. Other
periodic carriers and nonmatching endpoint pairs do not establish an edge
interval by these rules.

Evaluating one closed linear-sweep profile produces one side face per oriented profile entity. A line produces a planar side face, an arc produces a cylindrical side face, and an interpolation spline produces a ruled NURBS side face. Each profile vertex produces an edge parallel to the sweep direction. The exact signed area is the sum of line chord terms and circular-arc sector terms; a NURBS profile contribution is the signed line integral of its evaluated carrier over every nonzero knot span. The material lies to the left of each directed profile entity: the area of the outer profile is positive and the area of a hole profile is negative. The section normal points out of the upper cap and into the lower cap. The normal of a planar or a ruled NURBS side face is the entity direction crossed with the section normal, and points out of the material. The normal of a cylindrical side face points away from its axis, and out of the material only where the arc runs counterclockwise; the face over an arc that runs clockwise is reversed. The two cap loops use the profile edges in opposite directions, and every cap or longitudinal edge has exactly two face uses. Cap-face pcurves are the section entities in the cap plane's `(u,v)` frame: lines remain lines, arcs become exact rational quadratic arcs, and interpolation splines retain their degree, intrinsic knot vector, control points, weights, and orientation. A planar side face uses profile distance and sweep offset as its parameters. A cylindrical side face uses profile angle and sweep offset. A ruled NURBS side face uses the profile's intrinsic parameter as `u` and normalized translation fraction `[0,1]` as `v`; its `u` degree, knot vector, control points, weights, and periodic flag are the profile's, its `v` degree is one with knot vector `[0,0,1,1]`, and each directrix pole is duplicated at the lower and upper cap translations with its weight duplicated. Its cap-edge pcurves hold the sweep offset constant and its longitudinal-edge pcurves hold the profile parameter constant. A multi-profile solid sweep has one outer profile that strictly contains every hole profile. Hole profiles are pairwise disjoint, unnested, and oriented opposite the outer profile. The stored section loops need not wind so: the reader turns a profile whose area has the other sign.

The cap loops produced from the outer profile are outer boundaries, cap loops
produced from hole profiles are inner boundaries, and every single-loop side
face has an outer boundary.

Evaluating a one-circle linear-sweep profile produces two planar caps and one
cylindrical side face. Each cap circle is one closed edge with one seam vertex.
The cap and side coedges form a two-use radial pair. The side face has one
closed loop at each axial bound. Cap pcurves retain the circle's section-space
center and increasing full-turn parameterization; side pcurves run from zero
through `2π` at constant sweep offset.
Each cap's sole loop is its outer boundary.

A feature owns each mixed generated-entity table bounded by its `AllFeatur` row. The array's compact-integer count is not limited to a one-byte or 64-entry range. A positional entry has a canonical entity-reference identifier, a compact entry class, and a positional body. The first counted entry can instead be a prototype whose `f7 <entry-class>` prefix supplies the class omitted after its identifier. A class `200` entry carries its source section entity's external identifier immediately after the class when that lane is populated; a structural marker in that position leaves the source absent. Classes `210`, `219`, and `2017` carry a related canonical entity identifier immediately after the class. Class `214` has a related-entity form with the same lane; its other positional bodies do not define that relationship. Classes `210`, related-form `214`, and `219` follow the related identifier with state byte `00`; class `2017` follows it with state byte `00` or `01`. These related identifiers occupy a separate namespace from the class-200 source section entity. A class `212` entry carries two canonical entity identifiers after the class: a loop-history head and a tail identifier. A class `2006` entry carries the canonical identifier of a class-212 entry of the same table first in its body. An entry normally closes with `e3`; a final related-form entry can terminate at the following `f2 f7` table separator after its state byte. An `e3` byte inside a canonical two-byte typed integer is not a record close. A table surface identifier denotes geometry generated or modified by that feature. When that surface is the carrier of a connected face, the face's owning body is an output of the feature. A complete class-210 surface transition resolves through one related-form class-214 entry in the same table: the class-210 related identifier names the class-214 non-surface entity, and the class-214 related identifier names the preceding materialized surface. The class-210 entity names the resulting materialized surface. Every transition in one complete table has distinct preceding, intermediate, and resulting identifiers. For a thicken operation, each placed planar source/result pair is parallel, and the common nonzero absolute normal separation is the operation thickness.
The source row's reversal flag orients its plane normal. When every placed
planar transition has the same signed separation along that oriented normal,
positive separation selects the forward side and negative separation selects
the reverse side. A result row has the opposite reversal state from its source.
Mixed signed separations do not define a one-sided thicken operation.
Each preceding surface identifier in a complete thicken transition names a
face in the regenerated result of the feature identified by that surface
row's `feat_id`. The ordered source roster is the thicken face selection.

In a mixed generated-entity table whose leading run has entry class `254`,
that run is the ordered visible-surface sequence. Entry-class `214` rows after
the visible run are nonvisible replay surfaces. A contiguous class-214 window
is one replay of the visible sequence only when it has the same length, every
identifier resolves uniquely in `NovisGeom`, every visible identifier resolves
uniquely in `VisibGeom`, all rows belong to the table's owning feature, and the
surface families agree position by position. Nonmatching class-214 entries
between complete windows are independent construction surfaces.

Generated carrier lookup spans every mixed generated-entity table owned by the
feature. A source section entity binds a neutral carrier only when exactly one
owned table entry carries that source identifier and its leading entity is a
materialized surface in that table. Multiple owned tables are not ambiguous by
themselves; duplicate source bindings across them are ambiguous.

A table-class-100 entry references a generated entity. When exactly one other
feature owns a class-200 entry for that entity identifier, the referencing
feature depends on that generating feature. A self-reference does not add a
history dependency. Competing generating owners leave the dependency
unresolved.

For each feature, every materialized surface identifier in its owned
generated-entity tables declares a regenerated-result face identity when that
identifier has exactly one surface row and the row's `feat_id` is the owning
feature. This includes materialized cap and transition entries as well as
class-`200` entries. The result state names that face as
`surface#<geom_id>`. Duplicate identifiers, missing rows, and rows owned by
another feature invalidate the feature's complete face-result state. A
generated face selection is valid only when its producer feature and
`surface#<geom_id>` identity occur in that producer's result state.

A result identity without a current face-side use remains a feature-result
identity. Its roster does not admit a body face: carrier, orientation, boundary
and loop checks remain independent. The complete result roster is not a
subset chosen by plausible geometry or the affected-geometry list.

A regenerated-result edge identity is declared for each unique `crv_array`
topology row whose `feat_id` is the producing feature. The topology row is
already a complete materialized edge record: its two face-side identifiers and
two successor-edge identifiers are bounded by the row grammar. If the same
curve identifier occurs more than once in the complete curve namespace, that
feature's edge roster is unresolved. The result state names a declared edge as
`curve#<crv_id>`. An affected edge that is absent from the current B-rep binds
to this result identity only when its unique topology row and producing
feature result state both declare `curve#<crv_id>`.

`edg_id_tab_ptr`, `lo_id_tab_ptr`, `bnd_type`, `used_bodies`, `geom_lists`,
and `dtm_id_tab` declare feature-owned geometry tables. Each table retains its
declared compact count and the entity-class identifier following its `f7`
marker. The label selects the edge, loop, boundary, body, geometry-list, or
datum identifier namespace independently of that class identifier.

A named `lo_id_tab_ptr` table can be followed in the same feature row by
`e0 01 lo_hist 00 f8 06`. The value `6` is the stored loop-history record
width. Exactly the table's declared count of loop-history records follows.
Each record has six logical slots: the feature-local loop identifier,
subtype, three operands, and the required loop type. Identifiers, subtype, and
type use complete canonical compact integers. In the three operand slots,
`f6` is absent, `e4` is one, and `e5` occupies two slots with zero in both.
A zero run may not cross into the required final type. Physical token count
therefore differs from logical slot count; original token bytes remain
separate from their expanded values.

After all six slots, a record ends at `e3` or
`f1|f2 f7 <reference> e3`. Only the final record may instead meet the next
named-record header directly, or end at an `f2 f7 <reference>` table
separator that meets the next array header `f8 <count> f7 <class> fb`
directly. That array header is not part of the record. The final type is
never an optional trailing field, and the terminator is not one of the six
logical slots. Record order is the loop roster order. Incomplete fields, extra
tail fields, early closes, and nonfinal named or table-separator boundaries
define no complete loop roster. Subtype and type
values do not by themselves resolve the three operands or a current boundary
network.

Records of subtypes 750 through 757 have an absent first operand and zero in
the second and third operands. Subtypes 750 through 753 have loop type 700, and
subtypes 754 through 757 have loop type 701. A subtype-759 record has loop type
701 and an absent third operand. When present, its first operand is the loop
identifier of exactly one earlier record of type 700 in the same feature's loop
history. A missing, repeated, or later record, or a record of another type,
leaves that join unresolved.

A subtype-767 record has loop type 700, an absent second operand, and third
operand one. Its first operand is a loop-history head. It names the boundary
surface of the loop through the generated-entity tables of the record's
owning feature: exactly one class-212 entry carries that head, exactly one
related-form class-214 entry has the class-212 entity as its related
identifier, and the class-214 entity identifier is the materialized
`srf_array` identifier of the boundary surface. The curve network of that
surface is the set of `crv_array` face uses that name it. A missing
or repeated class-212 or class-214 entry, or a class-214 entity that is not a
materialized surface, leaves the boundary surface unresolved.

The implicit `AllFeatur` entity table begins at section-body offset zero with
`e0 00 Sld_Features 00`. A section body without this root does not carry the
walker-order table.

Named records in `AllFeatur` form one implicit entity table in walker order.
The zero-based walker ordinal is the entity identifier used by `f7` references.
Each reference retains its containing source entity, target entity, and target
resolution state. These walker identifiers are not sketch external identifiers
and do not directly select `segtab` or saved-section entities.

`strong_parents` is the ordered set of earlier modeling features consumed to
regenerate the owning feature. It is a dependency relation, not feature-tree
containment.

`parent_table f8 <count> <ids...>` is the owning feature's ordered
regeneration-parent table. Its compact integers are modeling feature
identifiers. Both `parent_table` and `strong_parents` contribute dependency
edges; neither establishes feature-tree containment.
An unlabelled two-parent datum replay is admitted only when a named
two-parent prototype in the same stream establishes its preceding structural
prefix. Both prototype and replay must name the datum in a unique owned
single-entry class-zero table. The replay's complete array and terminator must
identify one unambiguous pair of distinct parent features.

A generated sketch-plane datum is identified by its unique `DatumIds` entry.
Its section plane is the parent datum other than the `gsec3d` orientation
reference in the unique `Parents` row containing that orientation-reference
feature. Its owning feature has a unique single-entry class-29 or class-64
table naming that non-surface datum as a class-zero entity.
An unrelated feature's parent row does not select the section plane.

`dtm_id_tab [f1|f2] f8 <count> f7 <class> fb e2` is followed by exactly
`count` entries. The first is a named `dtm_id` with an optional named `dim_id`.
Each later entry has the same names, or the additional-entry form of a
positional table. These identifiers occupy the outer
datum namespace used by `gsec3d.plane_id`; they are distinct from
`ActDatums.srf_array.geom_id` values.

Within one `AllFeatur` stream, the named `dtm_id_tab` establishes the table
class for following positional feature rows. A positional table begins
`f8 <count> f7 <class> fb e2`. Its first entry begins
`f7 <class + 1> <dtm_id> <dim_id>`. Each additional entry begins
`[f1|f2] f7 <class> e2 <dtm_id> <dim_id>`. The datum and dimension identifiers
use canonical reference-id encoding, and a datum identifier of `4000` hex or
more uses the packed form `c0..df XX YY`; `f6` is a null dimension identifier.
Exactly `count` datum identifiers belong to the owning positional feature row.
Table-class state does not cross an `AllFeatur` stream boundary.

In `DEPDB_DATA`, section-level `dtm_id_tab` and `parent_table` records belong
to the unique procedural recipe feature stored in the same section.

An outer datum identifier resolves through the generated-entity table that
contains it. When that table's owning datum feature has one `parent_table` row,
the nested reference-plane geometry identifies one datum parent by
`ActDatums.srf_array.feat_id`; the other unique datum parent is the sketch
plane.

`ActDatums` stores datum-plane geometry as `act_datum_geoms → srf_array` records. Each section includes one named datum row and can include positional `<gid> 22 ...` rows. For positional datum rows, `outline` stores two diagonal corners. Exactly one corresponding coordinate pair must compare equal; that pair supplies the positive plane normal and equation `x_k = p0[k]`. Zero or multiple equal pairs leave the positional plane unresolved. Datum names do not define their geometric orientation.

Within the counted `ActDatums` `srf_array` frame, a positional datum row uses
the complete compact-integer `geom_id` and `feat_id` fields, `geom_type = 22`,
an orientation byte, `boundary_type = 01`, and `next_geom_ptr = 0`. The frame
count bounds the rows; bytes outside the frame do not start datum rows. The
row body contains four environment scalar slots followed by the six outline
corner slots and ends before the next validated row or the containing frame
boundary.

The datum surface row's `feat_id` is the owning modeling feature identifier.
The row's `geom_id` remains the separate datum-geometry identifier used by
`gsec3d` plane references.

Plane lookup keeps the datum-geometry and model-surface namespaces separate. A
reference is eligible only when one namespace supplies one complete plane
equation. If one numeric identifier has both a unique complete `ActDatums`
datum plane and a unique complete model-space plane carrier, the reference is
ambiguous; neither namespace takes precedence and the section placement remains
unresolved. A unique complete candidate in one namespace remains eligible.

`FeatDefsDtm` `matrix` records are display or saved-view matrices under `View`, `viewattr`, `world_matrix`, and `model2world` records. They do not define datum-plane placement.

`gsec3d_ptr` binds a 2D section to its placement, saved-section data, plane references, reference planes, order table, and dimension tables. `plane_flip` negates the sketch normal and extrusion side when it is not `f6`.

`place_instruction_ptrs` declares an entity-reference class. Each instantiated
positional row begins `f1 f7 <declared-class> e3`, followed by instruction
type, scalar offset, nullable dimension, nullable reference, nullable first and
second geometry operands, and two membership selectors. The scalar offset
column uses the unit-token table: `18` is `0.0`, `0d` is `0.25`, `0e` is `0.5`,
`0f` is `1.0`, and `10` is `-1.0` (not the row lane where `0d` is `-1.0` and
`0f` is `0.0`). Repeat tokens `e4`, `e5`, and `e6` have no preceding offset
scalar in this single-column field and are unread. Other forms use the variable
scalar lane. `f6` is null in an identifier lane. Instruction type 20127 with exact zero offset, null
offset, null dimension and reference, the `gsec3d` reference datum as its first
geometry operand, null second geometry operand, and zero membership selectors
places the section at zero offset from the standard datum parallel to the
generated cap. Repeated identical rows are identical regeneration states of one
placement.

In `gsec3d` placement, the reference-derived section frame follows the
orientation rule in §8.2. The section-to-model transform is a proper
right-handed rigid transform. For perpendicular sketch and reference planes:

```text
n      = sketch_plane.normal
u      = reference_plane.normal
v      = cross(n, u)
origin = sketch_plane.offset * n + reference_plane.offset * u
model([s, t, 0]) = origin + s*u + t*v
```

A set `plane_flip` or section `flip` negates `n` and its plane offset. Apply
these flips independently. A set reference `flip_flag` negates the reference
normal and its plane offset before projection.

For the blind class-917 `204, 203, 200, 200` layout, the type-20127 placement
selects the unique construction datum parallel to the materialized cap and
perpendicular to the referenced orientation datum. The cap must have nonzero
separation from that datum. Its complete square outline supplies the generated
cylinder center. Translating the section origin within its plane so the saved
circle center maps to that cylinder center preserves the stored sketch
coordinates and fixes the model-space profile placement.

Parallel plane references and set flip fields do not use this transform case.

### Shell operations

Root feature-definition class `928` selects a shell operation. The feature's
unique owned dimension of kind `209` stores the positive wall thickness in
the principal model length unit. The `geoms_affected` surface identifiers
select the removed faces. Each surface joins its generating feature through
its surface row and that feature's result-surface roster. A roster whose
identifiers occur once, but of which only some join, is a partial selection: it
keeps its source order, names each face through its unique surface row when that
row's `feat_id` feature precedes the shell, and leaves each other member as a
native pick of its identifier. A roster that has a repeated identifier, or no
identifier with a surface row of another feature, stays a native selection. The
source surfaces of a thicken and of a merge follow the same rule. A missing,
repeated, non-positive, or unread wall dimension leaves thickness unread.

A shell class-210 result surface can link directly to its preceding surface.
A related-form class-214 entry of the shell's table with a non-surface entity
can name a surface that no class-210 entry links. For a feature that stores no
affected-geometry array, that surface is read as the removed face; this reading
is an assumption (DE-45). The entry selects the face when the table
holds one such entry and at least one class-210 link, every link resolves to a
preceding surface, and the named surface is the only result surface without a
link among the producers of the named and the linked surfaces. Otherwise the selection is unread (DE-45). The `geoms_affected` identifiers take
precedence.

When such a link joins two planar surfaces with opposite face senses, the
carrier frame and stored face sense define the preceding outward normal. The
signed separation along the outward normal gives the wall side: negative
selects inside and positive selects outside. At least one link joins planar
surfaces, and all planar links agree in sign and in magnitude with the wall
dimension. A link to a curved surface, or to a surface without a placed
carrier, gives no separation, and the planar links decide. A link without a
unique preceding or result surface, or a conflict between planar links, leaves
direction unread.

### Flat sheet wall form

A class-`942` feature row with `feat_type_ptr.form` equal to `1024` defines a
flat sheet wall. All current rows for the feature must agree on this class
and form. The owner-bound section supplies the wall profile through the same
unique definition and section-transform join used by section sweeps.
The unique owner-bound `dim_array` dimension of type `9` stores the signed
wall thickness; its absolute value is the thickness in model length units.
Repeated thickness dimensions must agree in signed value. An unread, zero,
or conflicting value leaves thickness unread. Other owners and dimension
types do not supply wall thickness. The signed value is retained separately
from the positive IR thickness, and the material side remains unread (DE-46).

### Flange wall form

A class-`952` feature row with `feat_type_ptr.form` equal to `0` defines a
flange wall. All rows for the feature must agree on the class and form.
The owner-bound type-`10` dimension is read as the bend sweep in degrees and
reports `creo/feature.flange-angle-assumed`. Repeated values must agree; an
unread or conflicting value leaves the angle unread. The attachment, height,
radius, relief, height datum, and direction remain unread and report
`creo/feature.flange-operands-unresolved` (DE-49).

## 7. DEPDB layout

`Sld_Xsections.xsec_geom.crv_array` rows store one-sided section contours with six-reference `[0, P, 0, N, S, 0]` tails. They do not encode final-solid loops or trim topology. Reconstruct the final B-rep by evaluating the profile and its `protextrude` or `protrevolve` operation. Embedded `1f 9d 10` streams use Unix-compress LZW with header flag `10` and block mode `0`; they contain display, XML, color, and shader data.
The fixed-prefix surface and parameter grammars do not by themselves establish
physical section ownership. A matching `srf_array` spelling inside physical
`DEPDB_DATA` does not make its bytes a visible-geometry namespace. The indexed
owner and the admitted record grammar are separate requirements.

The DEPDB `Xsections` section contains an independent
`Sld_Xsections > xsec_geom > srf_array` namespace. Its rows use the same fixed
prefix. Each named prototype row has boundary type `00`; every positional
replay has boundary type `06`. Other boundary types inside the counted frame
belong to row bodies. Cross-section identifiers do not join the material
model-face namespace. Their bounded positional parameter bodies use the same
scalar-token and row-boundary rules and remain in the cross-section namespace.
Plane rows use the standard or compact envelope layouts and the following
bounded local-system chunk without changing namespace ownership. A complete
held-coordinate outline or complete non-axis local frame defines a
model-coordinate cross-section plane carrier; it is not a material model face.

## 8. Additional record semantics

### 8.1 Scalar and datum tokens

A `0x99` DICT prefix maps to IEEE prefix `40 0E`.
Model-reference coordinate rows encode `ed <bytes8>` as the big-endian
IEEE-754 value `<bytes8>`.
Their `19 <bytes7>` and `32 <bytes7>` forms encode the big-endian IEEE-754 value
`3f <bytes7>`.
The `value` and `aux_value` slots of `dimtab_ptr`, the `value` and `guess` slots
of `var_arr`, and the coordinate, center, radius, and angle slots of saved lines,
arcs, circles, and conics use one section scalar lane. A token has the same
width and value in each slot, for each following byte. Prefixes `19..4a` use the
five-form lattice of §2.3: the positive leading IEEE bytes are `3c..40`, and the
negative leading bytes are `bc..c0`. Thus `28` supplies `3f`, `41` supplies
`bf`, `2d` supplies `40`, and `46` supplies `c0`. A seven-byte DICT form uses the
positive and negative head ranges of §2.3 and carries the six remaining IEEE
bytes. Thus `8a`, `d5`, and `dd` supply `3f ff`, `c0 03`, and `c0 0c`.

The lane has these one-byte constants:

| Byte | Value                             | Byte | Value    |
| ---- | --------------------------------- | ---- | -------- |
| `04` | the greatest binary64 below `1`   | `12` | `pi/2`   |
| `0d` | `0.25`                            | `13` | `2 pi`   |
| `0e` | `0.5`                             | `14` | `3 pi/2` |
| `0f` | `1`                               | `15` | `-pi`    |
| `10` | `-1`                              | `16` | `-pi/2`  |
| `11` | `pi`                              | `17` | `-2 pi`  |
|      |                                   | `18` | `0`      |

A prefix `00..02`, one of these constants, and `prefix + 1` bytes replace that
many low bytes of the constant's IEEE image. `18` takes one byte, so it is not a
cache index in this lane. The angle constants `11..17`, alone or after a prefix
`00..02`, supply no value in the `value` and `aux_value` slots of a labeled or positional dimension row whose
type is not an angle. A token of the lane that has no known
value, such as the fourth lattice form or `a4`, keeps its width and supplies no
value. A token that the lane does not define, or that ends after its field, takes
one byte and supplies no value. Full-width variable images keep their role-specific numeric or
opaque interpretation from §5.

In plane `local_sys` rows, `18 e5` encodes `[0, 1, 0]`. `18 10`, `18 e4`, `18 e6`, and bare `10` encode standalone zero values under their row-specific token rules.
The positional row scalar `0e` encodes `-0.5`.

Positional `ActDatums` plane rows contain flat `envlp(2x2)` and `outline(2x3)` scalar sequences without `f9` array openers. Their outlines use the held-coordinate plane rule of named rows. The datum-plane set includes the named datum row and positional `geom_type = 0x22` rows.

Named `srf_array` plane rows store `envlp\0 f9 02 02`, four parameter
limits, `outline\0 f9 02 03`, and two model-space corner triples. Their
`srf_prim_ptr(plane)` record stores `local_sys\0 f9 04 03` and twelve scalars.
Positional plane bodies store the four parameter limits and six outline
coordinates, an optional class reference, `e3`, twelve frame scalars, an optional
`e1` null contour pointer, an optional class reference, and `e3`. A non-null
contour record follows the frame close. The contour record does not change the
frame's twelve slots.

Construction-plane envelopes and frames use the `fillet_srf` scalar stream.
The constant selectors `0b` and `0c` supply 0.06 and 0.1. Selectors `11..17`
supply pi, pi/2, 2*pi, 3*pi/2, -pi, -pi/2, and -2*pi. Prefixes `00`, `01`, and
`02` replace the low one, two, or three IEEE bytes of their selected constant.
`eb <bytes4>` stores the first four IEEE bytes and four zero low bytes.
`18` is zero, `0f` is +1, `10` is -1, `2d <tail7>` reconstructs
`[40 <tail7>]`, and `46 <tail7>` reconstructs `[c0 <tail7>]`. The grouped
`41 <tail7>` form reconstructs `[bf <tail7>]`; `45 <tail6>` reconstructs
`[bf <tail6> 00]`; `5c <tail6>` reconstructs `[3f d1 <tail6>]`. Repeats expand
within their owning field: `e4`, `e5`, and `e6` add one, two, and three copies of
the previous scalar; `e7 <count>` adds the stated positive count. A run that
exceeds the field count leaves the field unread.

The frame matrix stores its axes in columns. Slots 0, 3, 6 form local x;
slots 1, 4, 7 form local y; slots 2, 5, 8 form local z. Slots 9 to 11 store the
origin. The matrix is orthonormal and right-handed. Local z is the plane
normal and local x is its parameter reference direction.

An active datum outline has exactly one equal coordinate pair. The frame
normal must be parallel to that coordinate axis and both outline corners
must lie in the frame plane. Its parameter rectangle reproduces the outline
box by the same rule as a hidden plane. The held coordinate retains its stored sign.
The neutral carrier keeps the stored frame origin, normal and reference
direction. The datum-geometry record retains the held-coordinate equation.

A hidden plane with distinct outline corners stores a bounding box. The four
parameter-rectangle corners, mapped through the stored frame, reproduce the
coordinate minima and maxima of that box. The limits are increasing in both
parameter directions. This rule applies to tilted planes as well as planes
parallel to a model coordinate plane. A one-point outline supplies no extent
and need not lie in the stored frame plane of a hidden construction plane
(`NovisGeom`). The complete right-handed orthonormal frame supplies the plane
equation and parameter axes. An active datum plane (`ActDatums`) still requires
the outline point to lie in the stored frame plane. When a positional active
datum construction plane (`Code01`, `next_surface = 0`) passes the complete
frame and outline agreement check with a non-axis-aligned normal, its stored
right-handed orthonormal frame supplies the reference plane carrier.

A stored construction frame requires a complete counted row.
Each materialized plane row in an incomplete counted array reports
`geometry.construction-plane-unread`. An incomplete frame, an invalid matrix,
or disagreement between the frame and outline also reports this code and
leaves the stored frame unread. Every decoded complete `local_sys` of
an owned datum-plane feature definition must state the same plane; disagreement leaves the
construction carrier unread with the same code. The disagreement note names the stored
local frame and stored outline. Hidden and active-datum planes supply reference
carriers. Their section namespace does not grant them solid-face ownership. An
`ActDatums` boundary plane that belongs to the material surface chain is not a
construction plane: its closed loop bounds a face of the body, such as the end
cap of a partial revolution.

CADIR assumption: when a positional hidden row has no admitted complete stored row,
two complete outline corners with exactly one held coordinate define an
axis-aligned reference plane at that coordinate. The other two coordinates
must differ. The carrier retains the first outline corner as its origin and
uses a neutral parameter reference direction. Each transferred carrier on this
path reports `geometry.construction-plane-envelope-assumed`. A complete stored
row takes precedence over this assumption. A one-point outline cannot supply
the assumed plane.

A `gsec3d_ptr.ref_planes` row stores a typed model reference. Its first four
fields are `plane_id`, `ref_type`, `ext_ref_id`, and `known_ext_id`; the last
name can be `seg_id`. The fourth field identifies the known section entity,
not a dimension or relation. A complete unique row whose fourth field equals
an incidence entity identifier supplies that entity's external model binding.
Absence from `segtab` alone does not establish an external reference.

`plane_id` is a model-item identifier in the namespace selected by `ref_type`.
Surface type `5` and edge type `6` are distinct namespaces. The reference type
uses the public `ProType` discriminator. An edge reference does not join a
datum plane because its integer identifier happens to match one. A table's
`f7` class reference is distinct from the model-item `plane_id`.
The six-integer prefix ends with `sub_index` and `flip_flag`. The selected
row declaration determines any following fields. A schema can declare another
collection qualifier after the fourth field. A non-null
external-reference qualifier, sub-item selector, or unhandled collection
qualifier requires its own complete grammar before projection. A missing or
ambiguous typed target does not supply geometry.

Only a complete surface reference whose geometry is a datum plane supplies a
datum normal. That normal orients a sketch in-plane axis only when it is
perpendicular to the sketch-plane normal. The resolved 3-D model item and the
section's owned location frame are separate inputs to a section projection.

### 8.2 Section topology

DEPDB stores a section directly below `gsec2d_ptr` when it is not nested in a
`feat_defs_<id>` record. Its `name` value `S2D<N>` supplies the section
identifier. When the namespace contains one section and one procedural-recipe
record, the recipe record's feature identifier owns the section. The section
retains the same `segtab_ptr`, `dimtab_ptr`, `relat_ptr`, `var_arr`,
`gsec3d_ptr`, and `p_saved_result` grammars as a nested feature definition.

A named `gsec3d_ptr` placement span begins at its record header and ends at the
first following `p_saved_result` record. If that close is absent, the span ends
at the next `gsec3d_ptr` header or at the enclosing definition boundary. Named
fields outside this span do not belong to the record. The placement's plain
`plane_id` field supplies the sketch-plane entity; an `e0 01 plane_id` field
inside `ref_planes` supplies the nested typed model-item identifier. It is a
datum-geometry identifier only under the complete surface-reference form; an
array class reference does not supply that identity.

Positional `segtab_ptr` replay ends at the first following section-table label,
including `dimtab_ptr`, `relat_ptr`, `var_arr`, `gsec3d_ptr`, `order_ptr`, or
`p_saved_result`, or at the next sibling `S2D<N>` record. Bytes in later tables
or sibling section records are not segment rows.

In an instantiated positional definition, the `S2D<N>` name terminator is
followed immediately by the unlabeled `segtab_ptr` array body. Its `f8` extent
bounds the section-entry table. Its first declared entry is the row that
precedes `f2 f7 <table-class> e2`; the later entries follow that close. Decoded line,
arc, and point rows are the entries with segment type `2`,
`3`, and `5`. A positional replay row body begins with its optional `c1 00`
type wrapper or its segment-type field and includes the terminal `e2` row
close. Type `12` is a bounded section curve. Both point fields are
non-null endpoint references and define its start and end loci, but the type
does not by itself define an analytic carrier. Its direction, center,
arc-orientation, vertical/horizontal, and radius fields retain their stored
state. A type-12 row with a null endpoint remains opaque. Type `25` is a
section-reference line. Its two point fields are
nullable endpoint references; its center, radius, and secondary-radius fields
are null, and its arc-orientation field is zero. Its direction triple and
vertical/horizontal field retain the stored reference-line state. When both
point references resolve to distinct section coordinates, they are the ordered
endpoints of the reference-line carrier. A type-25 row participates as a line
in unary horizontal or vertical incidences and in perpendicular or parallel
line components. When its stored vertical/horizontal selector or one consistent
incidence component uniquely fixes a coordinate and both referenced endpoint
ordinates for that coordinate are present and agree, the row defines an
unbounded axis-parallel reference line. The other endpoint ordinates do not
define a finite extent. Other complete fixed-field segment families remain
opaque segment rows. The entity-reference header and segment rows use the same
framing and field order as the labelled `segtab_ptr` table.

The positional dimension table repeats the labelled template's `dimtab_ptr`
table-class reference in an unlabeled `f8 <count> f7 <table-class> fb e2`
header. The following entity reference selects the dimension-row class. The
first row follows that reference; later rows follow
`f3 f7 <table-class> e2`. All rows use the labelled dimension field order. A
table with at least two rows is self-identifying without a decoded labelled
template when the declared count is complete, every row has a defined linear
or angular dimension type, and exactly one array in the positional definition
satisfies this grammar. A one-row array does not establish its table family.

The positional variable table repeats the labelled template's `var_arr`
table-class reference in the same unlabeled array header and then stores its
variable-row class reference. The first row ends with
`f1 f7 <table-class> e2`; later rows are separated by `e2`. Its `f8` extent is
the number of variable rows. Each row replays `type`, `key`, `value`, `guess`,
`known`, `homogeneity`, and `uvar_id` in that order. A bare `18` in the
`guess` slot is exact zero when exactly three compact solver-state fields
follow before the row separator or next table boundary.

The positional relation table repeats the labelled template's `relat_ptr`
table-class reference and relation-row class reference. Its `f8` extent is the
number of relation rows. Each row replays `id`, `used`, operand vectors `a`,
`b`, and `c`, `sign`, `idim`, and `type`. The first row is a data row and ends
with `f1 f7 <table-class> e2`; bare `e2` ends each later row but the last one.
The last row ends at the first byte that opens no row token. A table of one row
has no `f1 f7 <table-class> e2`. The labelled table stores the same first row
as named fields. A table whose first or last row is unreadable is incomplete.

The last row of a table can be the terminal row: `a=[0,0,0,0]`, `b=[0,0,0,0]`,
`c=[15,0,0,0]`, no dimension, and type `24`. It relates no operands.

The positional solver-incidence table repeats the labelled `skamp_ptr` table
class in `f8 <count> f7 <table-class> fb e2`. Each row replays `id`, `type`,
`flags`, and `status`, followed by a counted nested item array. The nested
array repeats its own table and row classes and stores ordered `ent_id`/`sense`
pairs. `f1 f7 <item-table-class> e2` separates nested items, and
`f3 f7 <table-class> e2` separates incidence rows.
An incidence row can store an auxiliary frame between `status` and the nested
item array. The first such frame uses the labelled `aux` counted form; later
rows replay the auxiliary body positionally. The nested item array retains the
same item-table and item-row classes across these rows. A repeated item-table
class reference can immediately precede the array opener. The auxiliary frame
does not replace or reorder `id`, `type`, `flags`, `status`, or the incidence
items. Exactly one matching nested item array must occur before the incidence
row separator. A second matching array makes the positional row invalid; no
selector chooses one array. The final row may terminate at the end of the bounded
definition, at a named record, at a structurally complete following positional
table header `f8 <count> f7 <class> fb e2 f7 <row-class>`, or at a positional
table wrapper `f4 04|05 f7 <class>` followed by a complete array header `f8
<count> f7 <class> fb e2` or the next structural body marker. A following
table header with the nested item-table class is not a boundary; it remains an
ambiguous nested item array.

The positional relation-join table repeats the labelled `triples_ptr` table
class and stores exactly its `f8` count of `rel_id`, `eqn_id`, and `skamp_id`
triples. Each field independently uses `f6` for null.
`f1 f7 <table-class> e2` separates the prototype from the following triples;
bare `e2` separates later triples.
A positional feature definition may instead retain labelled `skamp_ptr` or
`triples_ptr` tables alongside its positional `relat_ptr` table. Each labelled
subtable uses its own named grammar and takes precedence over replay through
the preceding template class.

A positional `gsec3d_ptr` record begins with `07 S2D<N> 00`, followed by
`flip`, `own_ref_id`, `first_chain_ptr`, `quilt_id`, `plane_id`, and
`plane_flip`. The null prefix for `own_ref_id`, `first_chain_ptr`, and
`quilt_id` is `f6 e1 f6`. An inline first-chain object has its own complete
extent before the outer quilt and plane fields. A class reference after a
pointer close belongs to that pointer production; its class identifier is not
the outer plane identifier. Pointer-body bytes do not form positional integers.
Its reference-plane array then stores an `f8` extent, table-class
reference, `fb e2`, and row-class reference. Each row replays `plane_id`,
`ref_type`, `ext_ref_id`, `seg_id`, `sub_index`, and `flip_flag`; rows after the
first follow `f2 f7 <table-class> e2` and their nested row payload.
A row can store the saved line of its section entity after these integers:
`e3 f6 c0 80 02 e2`, the generation fields of a saved line, and the six scalars
`u0`, `v0`, `w0`, `u1`, `v1`, and `w1`. An `f1` or an `f7` class reference
follows the scalars. When `e3` follows the sixth integer directly, the fourth
integer is the zero-based position of the entity in `segtab`. When a seventh
integer comes before `e3`, the fourth integer is the external identifier of the
entity. The ends of the saved line are not the ends of the section entity. When
the entity is a line that holds `u` or `v`, and both saved ends have the same
value on that axis, this value is the coordinate of both entity ends.
The `S2D<N>` header, complete placement fields, and complete reference rows
remain present when a later field or row is incomplete.
The in-plane orientation is the unique referenced plane not parallel to the
resolved sketch plane. Its normal projected into the sketch plane defines the
positive section `u` axis; `v = n × u`. The intersection of the two plane
equations defines the section origin. Parallel support planes and non-plane references do not define
the section axis. The selected reference row supplies its own `ref_type`,
`seg_id`, and `flip_flag`; fields from another row do not orient the section.
A positional reference-plane selection requires exactly one complete
surface-reference row with the selected `plane_id`. Rows from another
model-item namespace do not participate in that selection. A duplicate or
missing eligible row leaves the reference-derived section placement unresolved.

An owner-less positional section definition can instead begin its placement
record `07 NONAME 00`; the flip, null prefix, sketch-plane, plane-flip, and
reference-row fields that follow have the layout above. Such a definition
stores its section-location frame without the `local_sys` label: an `f7` class
reference, the compact rotation body of the labelled field, and `e1 e3 e1 e3`.
The frame is read only when exactly one class reference followed by a body that
decodes completely as a compact rotation with an origin lies between the
`NONAME` header and the close, and it is read as the labelled section-location
frame. A bounded positional definition beginning `e3 S2D<digits> 00` also admits
this unique complete frame when the placement header is absent. The search
then starts at the definition boundary. A labelled section-location frame
supplies the section location in preference to the unlabelled form.
The same class-reference and compact-frame production occurs after a
`07 S2D<digits> 00` placement header. Four null fields `e1 e1 e1 e1` can
close the frame. An optional `entities_to_hide` class reference and its compact
entity identifiers precede these fields. The four successor fields are
`rigid_data`, `p_dg_data`, `p_cosm_data`, and `draft_setup_ptr`; the second
and fourth can instead open with `e3`. One `f0` or `f1` framing token can
precede each successor. Every admitted frame stays a separate record, so two
competing frames cannot select one placement.
The positional sketch-plane identifier also admits `c0 <high> <low>` for
values from `0x4000` through `0xffff`. A truncated or noncanonical image
states no identifier.

A frame read from a definition that stores no `07 S2D<N> 00` or `07 NONAME 00`
placement record states no sketch plane, plane flip or reference row. It is
not a model-space section transform: the frame is not proven to lie in model
coordinates (`DE-55`), and a positional definition with no owner feature
supplies no owner transform. The decoder states no section transform for such a definition
and does not take a plane from a neighbouring definition of the same class
identifier, an `S2D` name or a definition order.

A linear section frame is also complete when at least two distinct solved arc
centers bind through same-feature class-200 entries to complete positional
cylinders. The cylinders have one directed axis, each cylinder origin is the
model-space image of its source arc center, and every pair preserves the
section-space center distance. The directed cylinder axis is the section
normal. The unique right-handed rigid map from all center correspondences
defines the section origin and axes. Coincident centers, nonparallel or
oppositely directed cylinder axes, distance disagreement, or more than one
rigid map leaves the frame unresolved.

`order_table` entries are `ext_id`, `int_id`, and orientation-flag tuples. `ext_id`
references a section entity and `int_id` is the section's internal ordering index. The
table opener contains the first row, and exactly `count - 1` rows follow it. The first
row states a pair as each later row does, and the declared count includes it. Named
tables encode the first row as named `ext_id`, `int_id`, and `bitmask` fields;
positional tables encode the same three fields positionally. A first row with a null
field states no pair, and its table is incomplete. One `ext_id` and `int_id` pair can
occur on two rows that differ in `bitmask`; both rows count toward the declared count. A
table that pairs one identifier with two partners, or states one row twice, is
incomplete at that row, including a repeat or contradiction of the first row. An
incomplete table retains its complete row prefix but establishes no semantic joins. A
semantic join requires that every row for the selected `ext_id` names one `int_id` and
that every row for that `int_id` names the selected `ext_id`; conflicting keys do not
select a first row. A class-200 feature-generated-table entry stores the same `ext_id`
as its source identifier and stores the generated surface identifier as its leading
entity identifier. This explicit equality joins line, arc, and spline section entities
to their generated carriers; table position and family order do not define the join.

A saved entity with a unique internal identifier takes the corresponding unique
`order_table.ext_id` as its section-entity identity even when no `segtab` row
has that external identifier. More than one saved entity with the internal
identifier, or more than one `segtab` row with the external identifier, makes
the join ambiguous.
For a joined line, saved `end1` and `end2` are the section coordinates of the
first and second `segtab.pointid` fields. For a joined arc, saved `end1` and
`end2` likewise supply the first and second `segtab.pointid` coordinates;
`arcorient = 0` renders the first point as the angular start and the second
point as the angular end. The saved arc center supplies the coordinate of its
`segtab.cntrid`. Complete saved endpoints and centers participate in the
section coordinate equations and must agree with stored and constraint-derived
values. A joined saved circle supplies its center to the type-10
`segtab.cntrid` coordinate and its radius to that row's radius-reference
variable. Equal-radius solver incidences propagate that saved radius only when
all values in the connected radius component agree.
When both `var_arr` and the joined saved entity define complete line or arc
geometry, their ordered endpoints and carrier equations must agree. Conflicting
complete forms leave the section entity unresolved.

For a linear section sweep with a resolved model-space section frame, a complete
saved line joined through this chain generates a plane parallel to the sweep
direction, and a complete saved arc or circle generates a cylinder whose axis
is the sweep direction. The generated surface row must belong to the sweep
feature and have the matching plane or cylinder family.

Source-bound positional cylinders also define a blind linear-sweep extent when
every such cylinder owned by the feature starts in the resolved section plane,
has the same directed axis parallel to the section normal, and stores the same
positive finite length. The stored cylinder length takes precedence over
unbound same-feature plane offsets. A missing length or disagreement in start
plane, direction, or length leaves the extent unresolved.

The complete set of same-feature generated planes and positional cylinders
defines a blind linear sweep when every cylinder row transfers uniquely, has
one complete positional frame, and agrees on its directed axis, start station,
and positive finite length. The transferred cylinder carrier must agree with
its positional frame. A section transform, when present, must place every
cylinder start in the section plane and have a normal parallel to the cylinder
axis. A transferred generated plane normal to the axis is a cap and must pass
through a cylinder end; two distinct transferred caps must span the common
cylinder length. A transferred generated plane parallel to the axis is a side
carrier. Oblique transferred planes reject the construction. Generated plane
rows need not transfer because the bounded cylinder frames define both axial
ends independently. The directed cylinder axis is the extrusion direction and
the common length is the blind extent. Duplicate rows, duplicate cylinder
parameter records, other generated surface families, missing cylinder
transfers, or inconsistent carriers leave direction and extent unresolved.
For a class-29 cap table, each source-less cap identifier must resolve to one
placed or transferred plane carrier. When both carriers exist, their plane
equations must agree; a missing, duplicate, non-plane, or conflicting carrier
leaves the cap extent unresolved.

A transferred same-feature linear-extrusion surface also defines a bounded
carrier when exactly one NURBS parameter direction is nonperiodic degree one
with two poles and a clamped four-knot vector. Corresponding poles and rational
weights across that direction pair, and every pole pair has the same nonzero
finite displacement. The poles at the lower parameter bound lie in one plane
normal to the displacement. Every transferred linear-extrusion row must satisfy
this form and all such rows must agree on their directed displacement and start
plane. A section transform and transferred generated planes satisfy the same
start-plane, direction, side-carrier, and cap conditions as bounded cylinders.
Untransferred generated rows do not compete with the complete carriers. If both
NURBS parameter directions satisfy the linear two-pole form, the sweep
direction is ambiguous. The common pole displacement is the extrusion vector;
its magnitude is the blind extent.

The generated-table source identifier remains part of the owning feature's design record even when the corresponding positional section entity is not decoded. It identifies the source section entity; it is not a global geometry identifier or a generated-table ordinal.

The positional `order_table` opener is `f8 <count> f7 <table_class> fb e2 f7
<entry_class>`. The first tuple is the first row and closes with `f1 f7
<table_class> e2`; the following `count - 1` tuples are the later rows.
Later tuples are separated by `e2`. The final tuple may end directly at the
following named field or `f2 f7` table separator without an `e2` separator; the
separator is not part of the tuple.

The first row of an extended order table stores the additional field
`e0 01 rg_ref_id\0 f6` immediately after `bitmask`. Its positional form
stores the same `f6` immediately after the three ordinary fields and before
`f1 f7 <table_class> e2`. In this form every later row has exactly one
additional `f6` slot after `bitmask`. The slot is a null reference and supplies
no reference operand. It does not change the count, identifier join, or flag
semantics. The first row selects the three-field or extended form for the
whole table. A missing, non-null, repeated, or undeclared reference slot does
not form a complete row. An incomplete table has only its complete row prefix
and establishes no semantic join. Creo 11 through 13 ND
order tables admit this extended null-reference form.

A section arc bound this way supplies a cylinder radius from its `cntrid` and endpoint in `var_arr`; its axis direction is the resolved `gsec3d` extrude axis, and its axis point is the section arc center transformed into model space.

When a plane `srf_array.geom_id` equals a line segment's `ext_id` and both are
owned by the same section-sweep feature, the plane is the sweep of that line
along the resolved section normal. Its origin is either transformed line
endpoint and its normal is the cross product of the transformed line direction
and sweep direction.

A resolved `gsec3d` frame places every complete `var_arr` section point in model space. It places a `segtab` line as the line through its transformed endpoints and a `segtab` arc as a circle whose center is the transformed `cntrid` point, whose axis is the section normal, and whose parameter-zero direction is the section `u` axis.

The placed section is the owning sweep feature's profile input. For `protextrude`, the resolved section normal is the model-space sweep direction. Each solved sketch entity references the model-space carrier produced from the same `segtab` row.

`ent_tab` membership identifies solved trimmed section entities. The `segtab`
type wrapper supplies their construction class. A real row outside the trim
profile retains its class without becoming an outline row.

The positional `ent_tab.chains` opener is `f8 <bucket_count> f7
<table_class> fb e2`. Its first entry in a bucket repeats the entry class as
`f7 <entry_class> 00 e3`; later entries in that bucket inherit the class and
begin after a structural `e3`. Each entry stores `ext_id`, `ent_mode`,
`start_vtx`, `end_vtx`, nullable `center_vtx`, and a terminal zero. The opener
count is the number of hash buckets, including empty buckets, rather than the
number of entity entries.
Every bucket index from zero through `bucket_count - 1` is stored explicitly in
ascending order. Populated and empty buckets both contribute an index; a
missing, repeated, or out-of-order index makes the bucket frame incomplete.
Each populated bucket stores an array opener whose count is the number of
entries in that bucket. Empty buckets store no entry array and have an entry
count of zero. The named first bucket stores its entry count in `bucket_xar`;
later populated buckets store the count immediately after their bucket index.
The named schema prototype is one entry in the first bucket. A bucket is
complete only when its decoded prototype and positional entry bodies equal its
declared entry count exactly; missing and extra bodies both make it incomplete.

The `f2 f7 <class>` close of the named entity-entry schema precedes the
positional bodies in the first bucket. The `f4 04 f7 <table_class> e2` close
ends that bucket. Bodies between these closes are entries of the first bucket.
The named vertex entry stores its incident entity identifiers in `ent_ids` and
its vertex identifier in `vertex_id`. Vertex identifier zero is an incidence
identity. A positional entry without an array count ends at a zero attribute
byte, and the byte after it is a structural byte of `e0` or above. Two zero
bytes after two or more entity identifiers are therefore vertex identifier zero
and the attribute byte. A body with any other byte after the attribute byte is
not a complete entry.

`vert_tab` chains bind a solved trim-vertex identifier to its incident `segtab` external identifiers. This vertex namespace is the namespace used by `ent_tab.start_vtx` and `ent_tab.end_vtx`. A trim vertex with exactly two incident carriers can be solved as their intersection evaluated from `var_arr` or the joined saved-section geometry; its identifier differs from a `segtab` point identifier. A neutral sketch line uses its `ent_tab` start and end intersections, not the untrimmed carrier endpoints.
Both intersections must lie on an independently solved line carrier. A neutral
sketch arc likewise uses its `ent_tab` intersections as endpoints; both must
lie on the independently solved `var_arr` or saved-section circle carrier.
Native `vert_tab` rows are retained from their own complete entry bodies. Their
retention does not depend on whether either incident entity is present in the
decoded `ent_tab` subset.
The `ent_ids` array count is the number of incident entity identifiers and is
not fixed at two. The vertex identifier follows those entity identifiers and a
zero terminates the entry. Collision-chain entries may omit the `ent_ids` array
opener; in that form, every identifier before the final vertex identifier is an
incident entity. Geometric intersection coordinates are derived only for rows
whose incident identifiers are distinct and whose every carrier pair has one
intersection at the same section coordinate. This includes junctions with more
than two incident entities. An unsupported pair, a non-unique pair, or
disagreeing pairwise coordinates leaves the vertex unresolved. Repeated vertex
identifiers are semantically ambiguous even when each stored entry body is
complete. When complete `ent_tab` and `vert_tab` tables are both present, their
incident entity sets must agree after entity-to-segment identity resolution.
All stored, saved-section, and propagated coordinates for one trim-vertex
identifier must agree. Conflicting candidates leave that vertex unresolved.
When the two incident `segtab` rows have exactly one common endpoint
`pointid`, that point's complete `var_arr` coordinate is the trim-vertex
coordinate. This join applies to line-line, line-arc, and arc-arc incidences.
Without a unique common point, independently evaluated carriers must have one
unique intersection before a coordinate is assigned. Two circular carriers
define a trim coordinate at internal or external tangency. Secant circular
carriers have two roots and remain unresolved without an independent root
selector. A bounded line and circle define a trim coordinate only when exactly
one algebraic line-circle root has line parameter in the closed segment
interval. Two in-segment roots remain unresolved; roots on the infinite line
outside the segment do not participate.

The positional `vert_tab.chains` opener uses the same bucket-count framing.
Each populated entry begins with `f7 <entry_class>` and stores two incident
`ent_tab.ext_id` values, one trim-vertex identifier, and a terminal zero.

`p_saved_result` contains evaluated section entities and does not define the
authoritative solved trim topology. Its named table remains present when no
entity row is complete. Saved line rows may contain `f0 f7 <ref>`,
`f1 f7 <ref>`, or bare `f7 <ref>` references between their identity, attribute,
and coordinate fields. A replayed `save_entity_ptr(line)` row stores its
`gen_info` value `08` before the first coordinate; that byte occupies no
coordinate slot. A saved line row stores its identity as `<int_id> e2` or as
`<int_id> f7 <ref> e2`. A saved line retains its identity, references,
attributes, and ordered coordinate prefix when a structural boundary occurs
before all six endpoint-coordinate slots.
The saved line body begins at the row's first reference, attribute, or entity
identifier and ends after its final owned token. The following `e3` row
separator or named-record opener is not part of the body. The body preserves
the stored scalar and compact coordinate encodings independently of their
decoded endpoint values.
Named saved arcs and circles retain their identity and each decoded scalar
field when later center, radius, endpoint, or parameter fields are absent.
Positional saved arcs retain their uniquely joined identity and ordered
12-slot scalar prefix at a structural row boundary.
Named saved circle, conic, and dummy bodies begin after their entity labels and
end before the following entity label. A named saved arc body ends before its
first positional replay-row separator or the following entity label, whichever
comes first. Positional saved arc bodies begin at the row identifier and end
before the row-closing `e3`. These bodies preserve the exact stored fields
independently of decoded geometry.
A named saved line stores `id`, `end1`, and `end2`. Each endpoint is a
three-scalar array. Its `f1 f7 <ref> e3` close follows the `end2` scalars and
precedes positional line rows; `id` and `end1` precede that close. The named
record ends at the next `entity(` label, so fields of a following named
record, such as an `entity(conic)`, never belong to it.
The named endpoints and the positional endpoints use the same section space.

The line prototype can close with `f1 e3`; positional line rows follow that
close. In saved-section three-scalar coordinate fields and in saved-line and
positional saved-arc coordinate rows, `e4` and `e5` after a slot repeat that
slot's value once and twice. A standalone `18` before them is one zero slot, so
`18 e4` fills two zero slots and `18 e5` fills three. In a saved-line
coordinate row, `41` occupies
eight bytes, and `74` and `75` are positive DICT prefixes. Entity references may
also follow the sixth coordinate before the row-closing `e3`. Consecutive
`18 18` bytes are two standalone zero scalar slots; the first `18` does not
consume the second as a dictionary index.

`save_entity_ptr(spline)` carries `i_pnts f9 <count> 03` followed by exactly
`count` section-space XYZ triples. Every coordinate is a scalar-lane value.
The spline identity, declared point count, and complete point prefix remain
present when the point body is incomplete. Neutral spline geometry requires the
complete declared point count.
The retained `i_pnts` value body begins at `f9` and ends after the last complete
point triple. A complete `end_tangts` value body retains its `f9 02 03` wrapper
and six tangent scalars. A complete `params` value body retains its `f8
<count>` wrapper and all parameter scalars. Incomplete tangent and parameter
fields have no decoded value body.
The saved spline identifier is null when the spline is not assigned an
`order_table.int_id`. `end_tangts f9 02 03` carries two endpoint tangent
triples. `params f8 <count>` carries one scalar interpolation parameter per
point. The first parameter is zero and each later parameter is the cumulative
section-space chord length through `i_pnts`. In the `params` lane, `18` before
a parameter prefix is standalone zero; `6d`, `85`, `93`, and `9e` use the
positive DICT head rule; and `2d <tail7>` reconstructs `40 <tail7>`.
The neutral curve is the clamped cubic interpolation spline with four endpoint
knots, one simple knot at each internal stored parameter, `count + 2` poles,
point interpolation at every stored parameter, and first derivatives equal to
the two stored endpoint tangent vectors.

A saved-line family may contain a named `entity(point)` prototype between
positional line rows. Positional line replay resumes after that prototype's
`f1 f7 <ref> e3` close. A line row may end directly at the following named
entity record without an `e3` separator. After its six endpoint coordinates,
the row may carry six-byte `82..8f` state tokens and standalone `0f`, `18`, or
`e6` state markers before the row boundary; these fields do not alter the two
stored XYZ endpoints. In this lane, `18 e0` stores a standalone zero followed
by a named-record opener and is not dictionary index `e0`.

A saved entity identifier is an `order_table.int_id`; joining through that row's `ext_id` binds its evaluated geometry to the corresponding `segtab` entity. A join requires a complete order table whose rows pair the internal and external identifiers one to one. The internal identifier must occur on exactly one saved entity before this join applies. Saved rows sharing an internal identifier remain independent entities identified by their row offsets, with unread construction class. A saved line with two complete section-space XY endpoints supplies that entity's line geometry when its `var_arr` endpoints are relation-backed. The saved-entity and solved-`segtab` sets are one-to-one by entity family. After explicit `order_table` joins, exactly one unmatched saved entity and one unmatched solved entity of the same family bind as the unique remaining pair; multiple unmatched pairs remain unresolved.

The first positional saved row is the evaluated geometry of the entity that its
internal identifier selects, as is each later row. When the first `segtab` row
and the first `order_table` row have the same external identifier, that saved
row belongs to the first `segtab` row.

When a unique decoded `segtab` row and a unique `order_table` join bind a
complete saved line, arc, circle, or spline to an opaque segment family, the
saved entity supplies the standalone neutral geometry for that external sketch
entity. The opaque row retains the entity's solver identity and does not replace
the complete saved geometry. A complete `segtab` table and a compatible
same-feature generated surface binding make that entity profile geometry.
A solved type-10 `segtab` circle with a unique external identity is likewise a
closed one-entity profile when a same-feature generated cylinder binds that
identity. The stored class must be real before this binding forms a profile.
Without that generated-cylinder binding, the circle retains its stored class
and forms no profile through this rule.

A saved line, arc, or circle with complete section-space geometry and an
`order_table` join defines a neutral sketch entity under that row's `ext_id`.
Every saved-section row remains a sketch design entity when its analytic
coordinates are incomplete. Its decoded family and unique internal or joined
external identity select native sketch geometry; incomplete coordinates do not
remove the entity or constraints that reference it.
A saved entity without a joined segment row has unread construction class.
Saved evaluated coordinates and generated surfaces supply no stored class.
Without an `order_table` join, the entity retains its internal identifier.
A complete model-space section frame maps it to a placed line or circle curve;
profile membership requires its separate topology or generated-carrier binding.
Under a complete model-space section frame, saved line endpoints and saved arc
or circle centers map through the section axes; saved arcs and circles define
model-space circle carriers with the section normal and stored radius.
Under a resolved coplanar revolution axis, a circular section centered on the
axis generates a sphere and an offset circular section generates a torus.
It is a profile entity when a class-200 entry with the same `ext_id` binds it to
a same-feature generated plane or cylinder of the corresponding family. Without
that generated-carrier binding, the evaluated geometry retains its joined
segment class, or an unread class without that row, and establishes no profile
through this rule. A joined construction segment prevents the profile binding.
A generated saved circle is a closed one-entity profile. Its traversal uses the
stored increasing full-turn parameterization.
Generated saved lines and arcs use their evaluated section-space endpoints as
an incidence graph. A connected component is a closed profile when every
endpoint has exactly one coincident endpoint on another entity and traversal
consumes the component before returning to its starting endpoint. Open,
branched, self-incident, and incomplete components retain their entity classes
and form no profile. Traversal reversal is recorded independently for each
entity.

The named `entity(arc)` record is followed by positional generated-entity
rows. A locally supported row header follows the saved entity identifier with
`e2`, or with `f7`, one complete compact reference, and `e2`. An `e2` found
after unrelated bytes does not complete the header. This local grammar does
not establish the enclosing row boundary. The identifier joins
`order_table.int_id`, and the joined
`order_table.ext_id` supplies the entity kind from `segtab`. An arc row's
scalar body stores `center(3)`, `radius`, `end1(3)`, `end2(3)`, `t0`, and `t1`
in that order. The last two slots have the saved-arc parameter roles stated
above. A bare `18` in the third coordinate of each stored section point is
one zero slot, including before an angular parameter. A line row stores
`end1(3)` and `end2(3)`; a horizontal or vertical line is valid only when the corresponding endpoint coordinate is
equal. A complete saved entity supplies section-space geometry when its
`var_arr` carrier is relation-backed. For an arc row with complete center and
radius fields, `ent_tab` start and end trim vertices supply the arc endpoints
when both vertices lie on that circle. `arcorient = 0` orders the first trim
vertex before the second in increasing angular parameter.
When the saved arc also stores both endpoints, `end1` binds
`ent_tab.start_vtx` and `end2` binds `ent_tab.end_vtx`; these coordinates seed
the solved trim-vertex graph.
Each endpoint binding is independent: a stored endpoint seeds its bound trim
vertex exactly when it lies on the saved center/radius carrier.
The saved center/radius pair defines the circular carrier independently of the
endpoint fields. Trim incidence may intersect that carrier before either arc
endpoint is available; bounded arc geometry still requires both endpoints.

A named `entity(conic)` record with `type = 58` stores `end1(3)`, `end2(3)`,
`t0`, `t1`, `c1`, `c2`, and `local_sys` fields. `c1` and `c2` are the two
positive ellipse radii. `local_sys` is an `f9 4 3` frame: its first two rows
are the ordered in-plane unit axes, its compact third row is `(0, 0, 1)`, and
its fourth row is the section-space center. The frame must be finite,
right-handed, and orthonormal. The larger coefficient selects the major axis;
when `c2 > c1`, the second frame row is the major axis and the parameter
origin shifts by negative one quarter-turn. Equal complete `end1` and `end2`
triples with `t0 = 0` and an omitted `t1` denote a full ellipse. Otherwise,
finite increasing `t0` and `t1` delimit an elliptical arc.

In a positional feature definition, these generated-entity rows occur without
the `p_saved_result` and entity-family labels. The enclosing feature-definition
boundary limits the row region; a row is a saved entity only when its leading
identifier joins `order_table.int_id` and that order row's `ext_id` joins a
`segtab` row.
When both saved endpoints and exactly one center ordinate are defined, equal
endpoint distance uniquely determines the missing center ordinate and radius.
The endpoint chord must vary along the missing center axis; a stored radius,
when present, must equal the derived radius.

When no `order_table` row, the first row included, names a `segtab` row that lies between stored `segtab` rows whose internal identifiers differ by two, the omitted row has the intervening internal identifier if a saved entity of the same family carries that identifier. For an evaluated saved line, if one `ent_tab` trim endpoint equals exactly one saved endpoint, the other saved endpoint determines the opposite trim endpoint. A line without an inline carrier is then determined by its two trim endpoints only when they satisfy its stored horizontal or vertical selector.

The `segtab` positional replay stores `type`, three direction fields, two endpoint point
identifiers, `cntrid`, `arcorient`, `verhor`, two radii, and `ext_id`. Within each
fixed-width field group, `e4` expands to one, `e5` expands to two zero values, `e6`
expands to three zero values, and `f6` expands to one absent value. Expansion must end
exactly at the field-group width. A raw `verhor` value of `f5` adds one field before
`radius`.

`segtab` and `ent_tab` compact identifiers may use `e3` as the tail byte of a two-byte compact integer. Such a tail is data, not a row delimiter. A `segtab` replay row is accepted only when its complete positional fields end at `e2`. An `ent_tab` replay row begins after a structural `e3`, ends with its zero field, and its external identifier joins a decoded `segtab` row.

The first two direction fields of a line row are the components of its unit
direction along section `u` and `v`. A zero component states that both ends of
the line have the same coordinate on that axis. Two zero components state no
direction. A component of `f6` is not zero. When neither component is zero, the
line is oblique and its ends differ on both axes. Two `f6` components give no
direction to the decoder.

The other section rows have priority over a line direction and over the saved
line of a section reference. A direction or a saved line that contradicts them
supplies no coordinate and charges `section.line-evidence-contradiction`.
Directions and saved lines that contradict each other supply no coordinate
either and charge the same loss.
When `verhor` or an orientation incidence fixes a coordinate of the line, a
direction that fixes the other coordinate, or that is oblique, is a
contradiction. A direction that fixes the same coordinate adds nothing. A saved
line whose two ends differ on the fixed coordinate of its line is one
contradiction. That coordinate comes from `verhor` or an incidence, and from the
direction only when stored end coordinates do not contradict the direction.

For line rows, `verhor = 0` constrains the line vertical in section coordinates and `verhor = 1` constrains it horizontal. Other `verhor` values are not direction selectors.

A type-58 `segtab` row identifies a saved conic. Its direction triple is
zero, its point fields are absent and one, its center field is present, and
`arcorient = 0`. The stored `verhor` field is a separate selector; it does
not change the conic family. The two radius fields are references to the
saved conic's first and second coefficients, not a circle radius and a
secondary radius. An `order_table` match identifies a saved `entity(conic)`
record only within its proved section ownership. The entity identifier is
sketch-local and does not encode the geometry family. A conic owner takes
precedence over sense-based circular inference. An unresolved conic locus
remains native.

### 8.3 DEPDB profiles and operations

A `point` record stores a first section coordinate as an IEEE-fill scalar, a point identifier, and a second coordinate as an `18 <index>` reference into the record-local `0x46` cache.

`i_pnts f9 <n> 03`, `end_tangts f9 02 03`, and `params f8 <n>` encode an interpolation-point spline with endpoint tangent angles and parameter values.
When its saved entity identifier joins `order_table.int_id`, the corresponding
`order_table.ext_id` is the spline's section-entity identity. A generated
class-200 entry with that source identifier binds the spline into the owning
sweep profile and to its generated spline surface. Clamped spline profile
connectivity uses the first and last evaluated control points.

A native curve-expression record states `entity_type: crv_fr_eqn` and whether the source record is a backup.

A curve-from-equation entity stores `expression f8 <count>` followed by exactly `count` NUL-terminated UTF-8 source lines. When a line holds bytes that are not UTF-8, U+FFFD replaces them, the other lines keep their values, and the loss `curve-expression.text-not-unicode` names the entity. `entity(crv_fr_eqn)` is the active equation record and `backup_ents(crv_fr_eqn)` is its separately identified backup record. Source-line order is significant. Lines beginning with `/*` are comments. Executable lines use `identifier = expression`; identifiers referenced on the right-hand side are expression dependencies. Identifier binding is ASCII case-insensitive while source spelling is retained. A dependency symbol may carry one or more colon-delimited alphanumeric or underscore scope segments; the complete scoped symbol is one dependency. Numeric literals, quoted UTF-8 string literals, previously assigned identifiers, the reserved immutable geometric constant `PI`, and parentheses form expressions. Literal contents are not dependencies. `PI` has the value π and is not a dependency. Operator precedence from highest to lowest is grouping and function calls, right-associative exponentiation `^`, unary `+`, `-`, `!`, and `~`, multiplication and division, addition and subtraction, one comparison, logical AND `&`, and logical OR `|`. Numeric `+` adds; string `+` concatenates. Comparisons are `==`, `>`, `>=`, `<`, `<=`, and the equivalent not-equal forms `!=`, `<>`, and `~=`. Strings admit equality and inequality comparisons. Comparisons and logical operators return numeric one or zero; zero is false and every nonzero scalar is true. Function names followed by an argument list are operators rather than dependencies. The scalar function set is `sin`, `cos`, `tan`, `asin`, `acos`, `atan`, `atan2`, `sinh`, `cosh`, `tanh`, `sign`, `mod`, `if`, `bound`, `dead`, `near`, `min`, `max`, `log`, `ln`, `exp`, `pow`, `sqrt`, `abs`, `ceil`, `floor`, and `dbl_in_tol`. Deterministic string functions are `itos`, `rtos`, `search`, `extract`, `string_length`, `string_starts`, `string_ends`, `string_match`, and `string_pattern`; function names are case-insensitive. `itos` rounds its numeric argument to an integer. `rtos(real)` uses the real's decimal representation, `rtos(real, decimals)` emits the requested fixed number of decimal places, and a true third argument selects scientific notation. Scientific exponents contain at least two digits and omit a leading plus sign. Both conversion functions return an empty string for zero. `search` returns the one-based character position of the first substring occurrence or zero. `extract` uses a one-based character position and character count. `string_match` tests exact whole-string equality. `string_pattern` applies its regular-expression pattern to the complete string; an invalid or resource-exceeding pattern remains unresolved. `rel_model_name()` returns the current model name from the unique counted part filename; `rel_model_type()` returns `part` for a part document. `exists(string)` returns true when the case-insensitive string names an identifier declared by any assignment in the same complete program, independent of source order or conditional activation, or a decoded section dimension identified by `d<external_id>`. A decoded section dimension initializes `d<external_id>` with its value when every occurrence of that identifier has one equal decoded value. Linear and schema-defined values retain their stored scalar; angular values convert from stored radians to relation degrees. An unresolved or conflicting occurrence leaves the value unresolved while preserving existence. A name absent from those decoded namespaces remains unresolved. Circular trigonometric arguments and inverse-trigonometric results use degrees. `log` is base ten and `ln` is natural logarithm. A right-hand reference to a uniquely assigned program identifier binds to that assignment independent of source order. Evaluate assignments in source order; an assignment remains symbolic when a dependency has not yet acquired a value or an operation is outside its domain. Reassigning an identifier in any letter case replaces its preceding value; an unresolved reassignment leaves the identifier unresolved for following lines.

Tangent is undefined at angles congruent to 90 degrees modulo 180 degrees. `atan2` is undefined when both arguments are zero.
Hyperbolic functions use their real domains; a finite input is evaluated, and a result that is not finite remains unresolved.

`SOLVE` opens a simultaneous-equation block and `FOR` followed by one or more
comma- or whitespace-separated identifiers terminates it and declares the
ordered unknowns. An intervening top-level single-equals statement involving a
declared unknown is an equation with arbitrary expressions on both sides.
Equation dependencies are the identifiers in first-appearance order across the
left side and then the right side. A valid assignment that does not involve a
declared unknown is an auxiliary one-way relation in the solve block. An
auxiliary relation retains ordinary assignment-target semantics, participates
in the program identifier namespace, and evaluates when its dependencies have
values. An equation does not declare a parameter. A complete block retains its
ordered equations, auxiliary relations, unknowns, and aligned solution values.
At the terminating `FOR` line, a declared unknown takes the physical dimension
of its preceding value when that value is defined. An unknown without a
preceding value receives dimensions from unit-qualified operands, dimensioned
reserved constants, known quantities, and dimension-equality constraints imposed
by the equation expressions. Every exponent of every previously untyped
unknown must have one integral solution in the five canonical axes: length,
mass, time, angle, and temperature. An inconsistent or underdetermined
dimension system remains unresolved. A dimensionally valid affine equality is
then evaluated after known dependencies and block-local auxiliary relations are
applied. When the complete affine system has one finite consistent solution,
the solution in canonical relation units replaces the unknown values at `FOR`
and supplies following assignments. Unknowns may have different physical
dimensions; multiplication or division by a known dimensioned value supplies
the corresponding affine coefficient. A nonlinear system requires one
preceding finite numeric value of the resolved physical dimension for each
unknown. Block entry snapshots the ordered current values before invalidating
the unknowns. Those snapshots initialize the solve. An explicit numeric zero
is a value; an absent or nonnumeric value does not supply a default seed. A
preceding solved block can supply a current value for the next block. The system uses the same dimension
checks and replaces the unknown values only when its numeric residual equations
have one finite root with a full-rank local Jacobian. Other diagnostic starting
points can reject competing roots but cannot supply the accepted root. A root
is not a solution when any residual is nonnumeric,
dimensionally inconsistent, outside a function domain, or non-finite. Multiple
roots, a rank-deficient root, an underdetermined system, an inconsistent system,
or an unresolved dependency retains absent solution values. Non-smooth,
piecewise, and discrete function forms retain absent solution values unless the
affine reduction above resolves them without a numeric nonlinear solve.
An equality or ordering comparison between two affine forms is independent of
the unknowns when subtraction cancels every unknown coefficient. Such a
comparison has its constant Boolean value during the solve. `if` selects an
affine branch when its condition is constant, and `min` or `max` selects an
affine operand when the difference between its operands is constant. `bound`
and `dead` likewise reduce when the value and both bounds have pairwise
constant differences. `near` and `dbl_in_tol` reduce when their operand
difference and nonnegative tolerance are constant.
Entering the block invalidates any preceding
value of each declared unknown; that value does not supply following
assignments when the block remains unsolved. A malformed block is bounded from
its `SOLVE` line through its `FOR` line, or through the end of the program when
unterminated; no bounded line is interpreted as a sequential assignment.

`itos` and `rtos` accept every non-string scalar in canonical relation units.
`itos` gives the nearest integer. A zero result of `itos` and a zero argument of
`rtos` give the empty string.
The `rtos` decimal count and scientific selector are dimensionless.

The context-dependent function names `cable_len`, `cable_thick`,
`cbl_logical_file`, `eang`, `elen`, `edistk`, `ecoordx`, `ecoordy`,
`evalgraph`, and `trajpar_of_pnt` are operators rather than parameter
dependencies. Their arguments retain ordinary string-literal and parameter
dependency semantics. Their results resolve through the referenced cabling,
case-study, graph, or trajectory namespace.

The context-dependent function names `massprop_param`, `material_param`,
`mp_mass`, `mp_assigned_mass`, `mp_surf_area`, `mp_volume`, `mp_cg_x`,
`mp_cg_y`, and `mp_cg_z` are operators rather than parameter dependencies.
Their arguments retain ordinary string-literal and parameter dependency
semantics. Their results resolve through model mass properties, material
assignments, model paths, and coordinate systems.

On the right side of an assignment, the context-dependent function names
`has_value`, `match_value`, `average`, `value_by_argument`, `weighted_average`,
`value`, and `count_rows` query series or list parameters. They are operators
rather than parameter dependencies. Their arguments retain ordinary parameter
dependency semantics. Unary `min` and `max` likewise query a series or list
parameter; their two-argument forms compare ordinary scalar expressions. Query
results resolve through the referenced table-valued parameter.
On the left side of an assignment, `value(parameter,row)` and
`value(parameter,row,column)` select a cell of a list or series parameter.
`parameter` identifies the table-valued parameter; `row` and the optional
`column` are selector expressions. A table-cell target mutates that cell and
does not declare a scalar parameter named `value` or `parameter`. The table
identifier and selector-expression identifiers precede right-hand identifiers
in the assignment dependency order.

`rel_model_name:<session_id>()` selects the model identified by the decimal
session identifier. The scoped call is a model-context query, not a parameter
reference. Its result resolves through the referenced model namespace.

An assignment target may be a complete colon-scoped dimension or parameter
identifier such as `d7:0` or `width:fid_25:cid_12`. The assignment drives that
scoped item and does not declare an unscoped local parameter. A scoped target
cannot carry a new-parameter unit declaration. Its evaluated value becomes the
current value of the complete scoped identifier for following source lines.
Unscoped system targets use the prefixes `d` for a model dimension, `sd` for a
section dimension, `rd` for a reference dimension, `rsd` for a section
reference dimension, `kd` for a known parent dimension, `ad` for a driven
dimension, `p` for a pattern instance count, and `tpm`, `tp`, or `tm` for a
tolerance component, followed by one or more decimal digits. A system target
drives that system item, does not declare a user parameter, cannot carry a
new-parameter unit declaration, and supplies the complete identifier's current
value to following source lines.
A registered relation function may be a write target as
`function(argument,...) = expression`. The function identifier selects the
registered write callback; each argument is an ordinary expression. Target
argument dependencies precede right-hand dependencies in source order. A
function-write target does not declare a parameter and does not supply a scalar
value to the local relation namespace.

A `crv_fr_eqn` program containing calls to `abs`, `ceil`, `floor`, `extract`, `if`,
`itos`, or `search`, or containing `IF`, `ELSE`, or `ENDIF` control lines, is
not an evaluable datum-curve equation. Its source, assignments, and dependencies
remain native design data, but none of its assignments supplies a value or
derived curve.

`G` is the reserved acceleration 9.8 meters per square second and is not a
dependency.

`min(x,y)` selects `x` only when `x < y`; `max(x,y)` selects `x` only when
`x > y`. Both functions select `y` when the operands are equal.

A resolved basic custom unit owns its quantity type, reference unit, and
conversion pair. The conversion maps a reference value to an actual unit value
as `actual = offset + scale * reference`. Only basic temperature, quantity type
four, admits a nonzero offset. Normalize a value already expressed in the
actual unit by `(actual - offset) / scale` before reference-unit conversion.
If the reference map is `canonical = a_ref * reference + b_ref`, the composed
map is `canonical = (a_ref / scale) * actual + b_ref - a_ref * offset / scale`.
A zero or non-finite scale, unresolved or ambiguous reference, reference cycle,
or non-temperature offset leaves the conversion unresolved. Custom-unit names
do not select process-wide offsets.

An `xp_custom_sys_unit` stores six `unit_names` in length, mass, force, time,
temperature, and angle order. Its `_conv_factors` is a count-bounded array of
two-scalar conversion pairs indexed by numeric quantity type. The named first
pair uses `__scale f8 02`; the two slots are scale followed by offset. Later
pairs replay those slots positionally. The pair array belongs to a unit-system
conversion and has no per-pair custom-unit name or reference-unit name. It does
not define named custom units or replace their reference bindings.

Square brackets following a numeric literal or parameter expression contain a
unit expression. Identifiers inside the brackets are unit symbols, not relation
dependencies. Length symbols `nm`, `um`, `micron`, `mm`, `cm`, `m`, `km`, `in`,
`inch`, `ft`, `foot`, `yd`, and `mi` convert to millimeters. `sq_mm`, `sq_cm`, `sq_m`, `sq_in`, and `sq_ft`
are area units; `cu_mm`, `cu_cm`, `cu_m`, `cu_in`, and `cu_ft` are volume units.
Mass symbols `kg`, `g`, `mg`, `lb`, `lbm`, `slug`, and `tonne` convert to
kilograms. Time symbols `s`, `sec`, `second`, `Msec`, `min`, `minute`, `h`,
`hr`, `hour`, and `day` convert to seconds. Force symbols `N`, `newton`, `kN`, `dyne`,
`lbf`, and metric ton-force `ton` convert to kilogram-millimeters per square
second. `erg` and `joule` are energy units; `kW` and `MW` are power units;
`Pa`, `MPa`, `GPa`, `psi`, and `ksi` are pressure units. Angle symbols `deg`,
`degree`, `rad`, and `radian`
convert to relation degrees. Temperature symbols `K`, `C`, `F`, and `R`
convert Kelvin, Celsius, Fahrenheit, and Rankine to canonical kelvin values.
The power symbols `mW` and `MW` are case-sensitive: `mW` is 0.001 watt and
`MW` is 1,000,000 watts. Other defined unit symbols match ASCII
case-insensitively. Unit multiplication, division,
parentheses, and signed integer powers form compound dimensions. Affine
Celsius and Fahrenheit units cannot form compound units; Kelvin and Rankine
can. Addition,
subtraction, and comparison require equal dimensions. Multiplication and
division add and subtract base-dimension powers. An integer power multiplies
the powers, and `sqrt` divides even powers by two. `abs`, `min`, `max`, `near`,
`dbl_in_tol`, `pow`, `if`, `sign`, `mod`, `bound`, `dead`, `ceil`, and `floor`
preserve or validate dimensions. Circular trigonometric functions accept
angular quantities. Inverse circular trigonometric functions produce angular
quantities; the two arguments of `atan2` require equal dimensions. Evaluated
assignments retain their physical dimensions.
An assignment target may append a bracketed unit expression only when that
assignment creates the parameter. A dimensionless right-hand value is
interpreted in the declared unit; an explicitly dimensioned right-hand value
must have the same dimension. The parameter identity excludes the bracketed
declaration.

`ceil(value)` and `floor(value)` round to an integer after applying their
defined numeric tolerance. Their optional second argument selects a decimal
position after truncation to an integer. Zero rounds to an integer, a positive
value rounds digits after the decimal point, and a negative value rounds digits
before the decimal point. A value above eight leaves the first argument
unchanged.

`IF <condition>`, optional `ELSE`, and `ENDIF` occupy separate source lines and
may nest. `TRUE` and `YES` are numeric true; `FALSE` and `NO` are numeric
false. A resolved condition executes exactly one branch. An inactive assignment
does not change scalar state. When a condition cannot be evaluated, every
assignment it may execute is conditional and invalidates the preceding scalar
state for that identifier. An unbalanced conditional program does not evaluate
any assignment. Assignment activation transfers as `active`, `inactive`, or
`conditional` while every source assignment retains its identity.

Every local-parameter assignment is a distinct neutral design parameter. A
local source identifier assigned once is its parameter name. Repeated local
assignments use the parameter names `<identifier>#1`, `<identifier>#2`, and so
on in source order and retain
the unqualified identifier as `source_name`. A reference to multiple executing
or conditional assignments of one identifier is ambiguous and does not bind to
one occurrence. An unscoped `d<external_id>` dependency binds to its transferred
section-dimension parameter only when exactly one such parameter exists in the
model. Repeated dimension identities remain external source metadata even when
their equal values permit expression evaluation. Inactive assignments do not
define the current dependency.
Parameter dependencies precede their consumers when the unique dependency
graph is acyclic. A cyclic edge remains source metadata instead of forming an
invalid neutral dependency order.

The identifiers `r`, `theta`, and `z` define cylindrical curve coordinates over the normalized parameter `t` from zero through one. `theta` is in degrees, and a plain number that is added to an angle, or subtracted from it, in the program is in degrees also. `r` and `z` are plain numbers or lengths, and `theta` is a plain number or an angle; a program that gives one of them another dimension is not a helix. Constant positive `r` with affine `theta(t)` and affine `z(t)` is a circular helix: its angular travel divided by 360 is the signed revolution count, `z(1) - z(0)` is its signed axial rise, and `theta(0)` is its start angle. The source curve-equation entity retains its native placement axis as source data.

A curve-equation entity carries its placement in `local_sys f9 <dimensions> <count> <body>`. The scalar body is bounded by the following named field and uses the stateful local-system lane; it is part of the equation entity rather than a reference to a separate coordinate-system entity. For `f9 04 03`, twelve explicit slots form four stored triples: slots 0 through 2 are the first radial direction, slots 3 through 5 are the zero rank marker, slots 6 through 8 are the second radial direction, and slots 9 through 11 are the origin. The explicit slot language includes the `18 e5` basis-vector triple and the standalone-zero forms defined for feature-definition local systems. Orthogonal equal-scale nonzero radial directions define the unit axis by their normalized cross product. The cylindrical coordinates map through this frame as `origin + u*r*cos(theta) + v*r*sin(theta) + axis*z`. When this frame is complete and the program is a circular helix, the curve-equation feature transfers as a neutral `Helix` with the frame-derived axis origin and direction, source radius, signed axial rise per revolution, revolution count, start angle, and clockwise sense. An incomplete frame retains `HelixNativeAxis` and its native axis reference.

The curve-equation body `18 e4 0f e4 18 e5 0f 18 e6` expands to
`[0, 1, 0]`, `[0, 0, 0]`, `[1, 0, 0]`, and origin `[0, 0, 0]`.
The enclosing curve-equation entity selects this explicit support-frame
language. Surface plane rows and named analytic prototypes select their
compact rotation language through their enclosing record identity.

A sweep operation requires an independently unique join to its section before section placement can supply operation geometry. `ActDatums` is one placement substrate; its absence does not authorize a default axis or imply that the saved section has no frame. A complete saved section-plane equation and eligible typed model-plane reference can instead place the section. An extrusion uses the placed section normal as its sweep line; its operation extent and side state separately select the oriented side. A revolution additionally requires an independently established in-plane centerline or an exact external linear-geometry reference. The nested `gsec3d_ptr.ref_planes` section-entity identifier is reference metadata, not a revolution-axis selector. The bounded internal-centerline path requires complete segment and variable tables and exactly one nondegenerate line whose resolved endpoints have section coordinate `u=0`; both endpoints are placed through the owned section frame. A resolved frame without a unique operation-to-section join leaves the operation profile unresolved. Missing or ambiguous axis evidence remains unresolved unless a separately guarded generated-carrier rule supplies it. The `srf_array` row `feat_id` binds each materialized carrier to the generating feature. Extruding a section line yields a plane, extruding an arc yields a cylinder, and extruding an interpolation spline yields a degree-one ruled NURBS surface that retains the spline's degree, knot vector, control points, and weights along the directrix parameter. The feature's cap-plane offsets bound the translation parameter, including symmetric and two-sided spans. A closed profile yields cap planes. Each solved carrier in an `ent_tab` profile or a closed point-incidence fallback profile defines an unbounded surface of revolution independently of the operation's angular trim. A line parallel, angled, or perpendicular to the axis yields a cylinder, circular cone, or plane. A circular arc or complete circle with center on or off the axis yields a sphere or torus. An interpolation spline yields a full-turn tensor-product NURBS carrier. Saved analytic entities use their `order_table` source identity and same-feature generated-surface entry exactly as saved splines do. The projected carrier-to-axis vector defines the zero-azimuth direction; construction segments outside the resolved profile do not generate surfaces.

Each closed-profile vertex of a linear sweep defines a line carrier through its
placed section position in the normalized section-normal direction. The
feature's linear extent trims the carrier.

Each closed-profile vertex outside the axis defines a circular orbit carrier.
Its center is the orthogonal projection of the placed vertex onto the
revolution axis, its radius is the projection distance, and the placed radial
vector defines zero azimuth. The operation's angular extent trims the carrier.
A profile vertex on the axis is a rotational singularity and does not define a
circle.

Every bounded feature definition containing section design records is an
ordered planar sketch history node, including definitions containing dimensions
or constraints without geometry. Its sketch, entity, constraint, profile, and
standalone history-feature identities share the definition identity: the
numeric feature-definition identifier when unique, otherwise the bounded
record's source-offset-qualified identifier. A section with exactly one
resolved `gsec3d_ptr` placement owns placed sketch geometry. Other section
snapshots retain unresolved placement and do not generate model-space curves.
When the section transform has a generating feature identifier, that feature
depends on the sketch history node. The sketch node precedes its profile
consumer in construction order. Duplicate transforms remain native placement
records. When the transform names a generating feature, it also requires
exactly one transform for that feature; two definitions claiming the same
feature do not select a profile snapshot.
A filled-surface feature with one owned section definition and that definition's
unique generating-feature transform consumes the corresponding sketch as its
boundary path. A missing or ambiguous definition, transform, or generated
sketch leaves the boundary selection unresolved.

`FamilyInf.Sld_FamilyInfo.drv_tbl_ptr` is the configuration driver-table
pointer. The configuration-root identity is
`creo:family_info:driver_table#root`. `e1` is an explicit null pointer; `f7
<canonical-reference-id>` identifies a present driver table.
The pointer is a configuration-root record even when it is null. A referenced
form retains the canonical entity identifier. A binary null pointer establishes
that the binary configuration root has no family-table configurations.

Legacy ASCII persistence stores a family table as an object graph. The root is
the unique direct `drv_tbl_ptr` object whose parent object is named `Solid` or
`Sld_FamilyInfo` and whose payload is `->`. A `drv_tbl_ptr` nested below an
`instances` row is that instance's model target, not another root. A null root,
zero roots, or multiple direct roots does not select a legacy family table.

A selected root has one complete one-dimensional `items` object array and one
complete one-dimensional `instances` object array. Each array element is a
direct child of its array object and remains in source order. An item element
has an inline object payload and exactly one scalar field of each name `id`,
`type`, `invisible`, and `name`; the first three use type-1 signed integers and
`name` uses a type-10 string scalar. Item identifiers and names are not unique;
their zero-based array ordinal is the column key.

An instance element has an arrow object payload, a non-empty text `name`, one
type-1 signed-integer `attributes` scalar, one arrow `drv_tbl_ptr` model target,
and one complete one-dimensional `values` object array. Instance names are
unique. The values array has exactly the item-array length, and its inline
elements join the item columns by ordinal. Each value element has one type-1
signed-integer `type` scalar. Type `50` selects type-2 `value(d_val)`, type
`51` selects type-10 `value(s_val)`, and type `52` selects type-1
`value(i_val)`. An empty numeric array supplies no scalar. An empty array for
the selected numeric field leaves its cell empty when there is no scalar.
A missing, conflicting, mismatched, or incomplete selected field withholds
the table join and retains the source object graph.

Unix-compress streams with header `1f 9d 10` grow code width from 9 to 16 bits.
Code 256 is the first dynamic dictionary slot rather than a clear code.

### 8.4 Expanded primitive scalar arrays

`SolidPrimdata` is a PSB compound stream. The named fields `p1`, `p2`, `pts`,
`mv_p_xyz`, and `mv_p_NxNyNzxyz` use `f8 <count>` arrays whose count is the number of
scalar values, not the number of points. `p1` and `p2` contain XYZ endpoints.
`pts` and `mv_p_xyz` contain consecutive XYZ points. `mv_p_NxNyNzxyz` contains consecutive
six-scalar tuples in normal-X, normal-Y, normal-Z, position-X, position-Y,
position-Z order.

These fields use a primitive float32 lane. `00` encodes zero. The three-byte
vector macro `00 28 00` expands to `[0, 1, 0]`. A four-byte positive value beginning `46..4d` maps to
an IEEE-754 binary32 value by subtracting seven from the leading byte. A
four-byte negative value beginning `36..3d` maps by adding `89` hexadecimal
to the leading byte. The remaining three bytes are the unchanged IEEE-754
fraction/exponent tail. A scalar array is complete only when exactly its
declared count can be decoded.

Within `value(prim_tristripsetwithatt)`, `p_accum_set_size f8 <count>`
contains monotonically increasing cumulative vertex counts. Consecutive
differences are triangle-strip lengths and each is at least three.
`mv_p_xyz` supplies exactly the final cumulative count of XYZ positions. An
`mv_p_NxNyNzxyz` array supplies the same position count through complete
normal-position tuples and transfers its first three tuple values as vertex
normals. When a record contains multiple complete position representations,
their position sequences must be equal. Multiple complete normal-position
arrays must also have equal normal sequences. A disagreement invalidates the
triangle-strip record; source order does not select one representation.
Strip triangles alternate winding: `[i,i+1,i+2]`, then `[i,i+2,i+1]`.
The index and winding parity start at zero for each cumulative interval.
Each class-84 record owns its complete strip set. A record close discards all
vertex, edge, and parity state; a shared persistent segment does not join
strips across records. Missing, non-increasing, out-of-range, or incomplete
cumulative arrays do not define a strip set.

A complete `pgl_segref` row contains its own `p_seg_persistref` and the
following `primdata_container`. Primitive records in that container inherit
the enclosing display reference. Their coordinates and their positions in an
array do not select another owner. The named `pgl_primdata_group` stores its
rows in `segref_array`.

The `p_seg_persistref` fields are `obj_type = 112`, `type_of_reference`,
`table_id`, and `ref_id`. They select a persistent display object by the table,
class-handle, and zero-based ordinal rules in §8.8. For class 7, the selected
`pgl_segment.id` is separate from the reference ordinal and from
`pgl_segmentref.segment_id`. A resolved display reference does not establish
an analytical face. A model association requires an independent unique join
in the same owning model; equal identifiers alone do not establish ownership,
currentness, occurrence, or placement.

### 8.5 Model reference geometry

`MdlRefInfo` stores finite model-space reference lines under an
`ent_list(line)` prototype. The prototype declares `end1 f8 03` and `end2 f8
03`; each following `entity(line)` positional row carries six scalar slots as
`end1.xyz` followed by `end2.xyz`. Intermediate rows end at `e3`; the terminal
row ends at the following named entity record. The row prefix and display
attributes precede this six-slot suffix. The suffix uses the section-local
scalar cache and the signed coordinate DICT lane. `18` immediately before a
complete coordinate token is a standalone zero slot. A positional row defines
a line only when exactly six finite scalars consume the complete suffix and
exactly one byte offset starts that suffix. Zero or multiple qualifying starts
leave the row unresolved. The two endpoint positions are model coordinates in
the active principal length unit.

An `ent_list(line3d)` positional row repeats its canonical entity identifier
on both sides of `e3`, followed by its compact type and `e2` body opener. The
body fields include `end1.xyz`, `end2.xyz`, and `orig_len` as seven consecutive
scalars. A complete spatial line has a nonzero endpoint distance equal to the
absolute stored `orig_len`. The scalar run precedes the remaining positional
fields. Entity references and display fields before or after that run do not
contribute coordinates. The row body ends at the next validated row header or
the `ent_list(line3d)` block end. Exactly one seven-scalar run within that body
may satisfy the endpoint distance and stored-length invariant.

An `ent_list(arc_z)` positional row uses the same repeated-identifier and
`e2` body framing. Its explicit scalar form stores `center.xyz`, positive
`radius`, `end1.xyz`, and `end2.xyz` consecutively after the fixed row prefix.
Its coordinate suffix uses the tabulated-cylinder first-coordinate scalar
lane. That lane has precedence when a prefix has a different model-reference
mapping; a token without a first-coordinate form falls back to the
model-reference lane.
Both endpoints lie at the stored radius. For non-antipodal endpoints, their
ordered radial vectors define the circle-plane normal by their cross product.
A compressed diameter form omits the explicit center; its endpoint distance is
twice the radius, their midpoint is the center, and their shared model Z value
selects the model-Z plane. The first endpoint defines the reference direction.
The later parameter fields do not alter this carrier equation. Exactly one
explicit or compressed scalar run may satisfy the corresponding circle
invariant. The row body ends at the next validated row header or the
`ent_list(arc_z)` block end.

A model-reference entity uses its own stored type. Type 30 selects an ellipse;
its carrier still requires the complete frame, radius, and endpoint invariants
below. An `ent_list(conic)` declaration does not assign that type or field
grammar to every later positional entity. A row with another type requires its
own complete entity grammar and carrier proof. A sketch conic discriminator
does not assign model-reference conic semantics.

The named entity in `ent_list(conic)` declares compact `id`, `type`, and
`flip` fields; model-coordinate arrays `end1 f8 03` and `end2 f8 03`; scalar
fields `t0`, `t1`, `c1`, and `c2`; and a twelve-slot
`local_sys f9 04 03` body. The endpoint arrays use the model-reference
coordinate lane. Fields occur in the declared order, with `t0` and `t1`
optional. A decoded scalar owns its complete byte extent, including bytes that
match a later field header. No schema field occurs more than once; duplicate or
out-of-order identifiers, endpoints, parameters, coefficients, or local systems
make the named conic ambiguous. A `t1` body consisting of the single compact byte `11` stores
`t0 + pi`; it has no independent scalar payload and requires a decoded `t0`.
Within the local-system body, `4a` is the positive seven-byte
frame-coordinate form, and `18 e5` expands to the three
slots `[0, 1, 0]`; other slots use the same coordinate lane, including an `18`
standalone-zero slot before another complete coordinate; a terminal `18` is
also a zero local-system slot. The following `f2 f7` sequence bounds the body.
An `f2 f7` image inside a complete frame coordinate belongs to that coordinate;
when several images occur, only the unique image following a complete
twelve-slot frame is the field boundary. Decoded endpoints, parameters, and
coefficients are finite. The conic record retains its coefficients and parameter
fields without assigning ellipse semantics until its frame and carrier
invariants are complete.

A positional conic row repeats its canonical entity identifier on both sides
of the preceding `e3`, then stores `<id> <type> e2`. Its body begins
`02 48 10 00 eb 10 00 00 00 00 <flip>` and replays `end1.xyz`, `end2.xyz`,
`t0`, `t1`, `c1`, `c2`, and the twelve local-system slots in that order. The
compact `11` `t1` form stores `t0 + pi` while leaving the following coefficient
and local-system positions aligned. Decoded endpoints, parameters, and
coefficients are finite. Exactly one complete twelve-slot local-system prefix
must be immediately followed by the trailing compound record. Zero or multiple
qualifying prefixes leave the positional conic unresolved.

A type-30 conic record defines a complete ellipse carrier without interpreting
its parameter tokens when the first two local-system triples are finite
orthogonal unit vectors, the final triple is a finite center, and `|c1|` and
`|c2|` are positive. Their common plane normal is the normalized cross product
of the frame vectors. The larger coefficient magnitude is the semi-major
radius. Antipodal endpoints at exactly one coefficient radius establish the
corresponding principal direction: a major-radius endpoint supplies the major
direction, while a minor-radius endpoint supplies its in-plane perpendicular.
For non-antipodal endpoints, assigning `|c1|` and `|c2|` to the two frame
directions must produce exactly one mapping under which both endpoints are in
the frame plane and satisfy `(x/r1)^2 + (y/r2)^2 = 1`. The frame direction
assigned the larger radius is the major direction, oriented toward the first
endpoint with a nonzero major-axis projection. Equal coefficient radii have
equivalent mappings and use the first frame direction. Records that satisfy
neither proof, or admit two distinct unequal-radius mappings, do not define an
ellipse carrier.

### 8.6 `NeuPrtSld` element-color records

`element_colors` is a declared-count table in `NeuPrtSld`. Its named prototype
contains `element_id`, `color_inds`, and `surf_pl`. `color_inds` has two stored
index slots. `surf_pl` has two property slots described by `surfprop_ptr`.
The complete two-empty-property form has no contour identifier, loop
identifier, boundary role, or bounded-face ordinal.

The table opener is `f2 f8 <count> f7 <table-class> fb e2`. The prototype
names the item identifier, then `color_inds f8 02` and two index values, then
`surf_pl f8 02 f7 <property-class> fb e2` and a named `surfprop_ptr` with
empty body `e1`. Its second empty property follows
`f1 f7 <property-class> e2 e1`. A positional row stores the item identifier
and both index values, followed by the same counted property table whose
first empty property is introduced by `f7 <property-field-reference> e1`.
Between rows, `f3 f7 <table-class> e2` replays the table schema. The declared
count includes the named prototype. The final complete row reaches the next
named-record header without an extra face selector.

In this index lane, `e4` stores literal one and `f6` stores an undefined
index; canonical compact integers retain their index values. Each defined index selects a zero-based
`color_tab` row (§1.2). Index-slot order and undefined state remain explicit.
A nonempty property body does not use the two-empty-property grammar.
The decoder assumes that an `element_id` of `f6` selects the complete part.
This path charges `appearance.part-owner-assumed`, which names the appearance
binding. It accepts a defined first index with an undefined second slot, or two
equal defined indices.

An `element_id` comparison uses the owning model's topology face-reference
namespace even when no same-ID surface row is materialized.
Equal identifiers do not select one bounded face instance when that reference
has several contour-defined outer boundaries. A missing namespace match does
not permit an ordinal or nearest-identifier face assignment.

On a face of a solid, the first index slot selects the color of the side
outside the material. The direction of the carrier surface normal does not
change this. A defined first index with an undefined second slot therefore
selects the outside color of that face. The meaning of a second index that
differs from the first, and the slot order on a face of an open surface or
quilt, are not known (TP-13).

The decoder binds equal defined side indices to the only face with that
native face-reference identifier. It binds a defined first index with an
undefined second slot in the same way when the decoded body of that face is a
solid. A solid whose decoded body is not closed does not meet this condition.
Split faces and a surface identifier alone leave the owner unread. The
assumed part reference binds to the product definition. Assembly
part references, conflicting duplicate element rows, unequal defined side
indices, an undefined first index with a defined second index, a single
defined index on a face whose decoded body is not a solid, missing color
rows, and unmatched model-item identifiers charge
`appearance.element-unresolved` and get no binding.
One note per reason lists the elements.
Two undefined slots select no color.

A referenced row retains its known shading components as appearance
properties. Three known RGB channels and zero transmission supply its
opaque base color. Other transmission values have no alpha conversion;
unresolved channels and components charge `appearance.component-unresolved`.
The native section retains their tokens. An unread table header, repeated
field, repeated section, or unread row charges `appearance.table-unread`.
Complete rows before an unread row remain available by their stored indices.
A readable color row without a readable owner stays native and charges
`appearance.color-unbound`, including absent, null, and empty element tables.
Container-depth decoding retains native sections without this projection.

`DispDataColor` stores `ref_color_table`. Its empty body is `e2 f1`.
The one-label form is:

```text
e2 e0 00 ref_color_arr\0 f8 01 f7 <class> fb e2
e0 02 maximum\0 f8 03 <rgb>
e0 02 ambient\0 <scalar> e0 02 diffuse\0 <scalar>
e0 02 specular\0 <scalar> e0 02 spec_coef\0 <scalar>
e0 02 transmission\0 <scalar>
e0 01 threshold\0 <integer> e0 01 gl_ind\0 <integer>
e0 02 highlight\0 f8 03 <vector> e0 02 reflection\0 <scalar>
e0 02 bump_height\0 <scalar> e0 03 bump\0 e1
e0 02 decal_intensity\0 <scalar> e0 03 decal\0 e1 e0 03 texture\0 e1
e0 0a name\0 <text>\0
[e0 01 attribute\0 f8 02 <index> <index>]
e0 00 surfprop_ptr\0 e1 e0 0a label\0 <text>\0
e0 0a description\0 e1 e0 0a keywords\0 e1 f3
```

`maximum` uses the RGB grammar. Shading fields use the same lanes as
`color_tab`. `name` and `gl_ind` are display keys. `label` is display text;
the record contains no color-table index or model-item reference.
The decoder assumes that the label names the only complete `color_tab`
row whose RGB, shading, and highlight values all equal those in this
record. This inferred join charges `appearance.name-inferred` only when
the label is assigned to a referenced appearance. An unread display row,
an incomplete neutral table, or zero or several equal rows charges
`appearance.name-unresolved` and assigns no label. The display row alone
assigns no appearance to the model.

### 8.7 ASCII display surface records

An uncompressed ASCII `DispDataTable` can contain a `surf_ind_tab` array.
The declaration names identify each field; declaration numbers are local
schema keys and leading value-line integers describe object-tree depth.
The array count includes each stored surface record. A complete record stores
`surf_id`, `surf_color_inds [2]`, and `surf_pl [2]`. Each property-array entry
has one `placement_ptr`. `NULL` placement bodies remain empty properties.
Integer-array continuation lines retain their declared width; `$2*0` supplies
two zero indices. The record's carrier key is the `surf_id` value, not its
declaration number, tree depth, or position in the array.

An exact `surf_id` match is qualified by the owning model's topology
face-reference namespace. A same-ID surface row is corroboration, not a
requirement. Repeated edge uses of one reference do not define several
candidate identities. The complete ID, two-index, and two-empty-placement
record carries no separate contour, loop, boundary-role, or bounded-face
ordinal. Its ordered values remain native when the identity, appearance,
orientation, or occurrence owner is unresolved. Equal integers in another
model do not establish an occurrence-qualified join.

Stored compressed bytes are not ASCII records. This grammar applies only
after an ASCII display body is established.


### 8.8 PGL persistent-reference domains

Expanded `SolidPersistTable` contains a PGL display-object table. Its
`pgl_persist_table` names `table_id`; a handle names `ref_objtype` and
`num_objrefs`. A zero count has no object
array and a positive count agrees with its array's declared count. The named
prototype counts as row zero. `H`-suffixed and suffixless handle names do not
change those class roles. The optional `srf_prim_data_refs` wrapper is a
container, separate from the class-157 handle. `pgl_linestyle_Harr` names a
line-style array.

A named `pgl_persist_ref` stores `obj_type=112`, `type_of_reference`,
`table_id`, and `ref_id`. The reference selects the named table, the handle
class given by `type_of_reference`, and the zero-based object-array ordinal
`ref_id`. The reference's class 112 is not the target class. A handle class
need not equal its concrete row's `obj_type`: a class-140 shader
handle includes a reference to a concrete class-141 row. Preserve array order
and repeated stored object identifiers. A missing or ambiguous table or class,
or an out-of-range ordinal, leaves the target unresolved; table zero and
class seven are not fallback targets. Stream-local `f7` schema references
belong to a separate namespace.

A class-seven target's `pgl_segment.id` is separate from its array ordinal
and from `pgl_segmentref.segment_id`. Any proposed surface join must be checked
against the independent surface-reference namespace in the same owning model;
equal integers alone do not establish a bounded face, an occurrence, or a
display-to-model placement. Unmatched objects remain in the display namespace.
PGL display data does not replace analytical body topology or establish its
absence ([PTC, Introduction to pgl2pv](https://support.ptc.com/help/creo/view/r13.0/it/creo_view/adapter_install_config_guide/Config-PGL-Files/CVAdapterPGLIntro/Introduction_to_pgl2pv.html)).

### 8.9 Neutral geometric-tolerance attributes

The `NeuPrtSld` `attributes` field stores an object array. Its header has
`f8 <count> f7 <class> fb`. One close can stand before it: `f1`, `f2`, `f3`, or
`f4 <count>`. It closes levels of the preceding field. The first row labels `name`, `value`,
`ref_id`, `ref_type`, `ref_name`, `unit`, and `designated`. Later rows store
those fields in that order without the labels. A value has an `e2` compound
and a type: `32` is a real, `33` is a null-terminated byte string, `34` is an
integer, and `35` is a logical value. A named value prototype can introduce a
value class that later rows reference with `f7`. `ref_id` and `ref_type`
identify the attribute owner.

When the `attributes` field does not read, the reader gives up the
`NeuPrtSld` section as a `neutral-section` part (§10). A geometric-tolerance type
row or a dimensional row with a null `ref_id` or `ref_type` is a
`pmi-attribute-row` part. The section record retains the bytes of both parts,
so each part keeps only their length and digest.

In the attribute real lane, the single-byte tokens `07`, `08`, `09`, `0a`,
`0b`, `0c`, `0d`, `0e`, and `0f` encode 0.001, 0.003, 0.005, 0.01, 0.06, 0.1,
0.25, 0.5, and 1.0.
Tokens `00`, `01`, and `02` select a constant (including `12` for pi/2) and
replace its low one, two, or three IEEE bytes. Other real tokens follow the
scalar grammar in §9.1.

The `BasFullData` or `FullMData` `annot_elems` array stores annotation-element
identities. Each row has an `AE_Id`, `AE_Type`, `Annot_Id`, and `Annot_Type`.
`Annot_Type` 32 identifies a geometric tolerance. The `AE_Id` and `AE_Type`
pair selects neutral attributes with matching `ref_id` and `ref_type`.
`PTC_GTOL_TYPE` states the tolerance characteristic and
`PTC_GTOL_PRIMARY_TOL` states its magnitude in the model length unit.
`PTC_GTOL_1_DTM_PRIM_STRING`, `PTC_GTOL_1_DTM_SEC_STRING`, and
`PTC_GTOL_1_DTM_TERT_STRING` state the primary, secondary, and tertiary
datum-reference labels of the first tolerance segment. The corresponding
`PTC_GTOL_2_DTM_*` fields state the second segment's labels. A hyphen joins
labels in one common-datum compartment. A circled M or L after a label states
its maximum- or least-material requirement. A segment with a label outside this
grammar has no datum system: its tolerance states `unstated: members`, and the
decoder counts the label in `pmi.datum-label-unresolved`.
`PTC_GTOL_2_TOL_STRING` carries the displayed second-segment magnitude and its
tolerance-zone symbols.

`PTC_GTOL_1_TOL_STRING` stores the first segment's displayed value. One leading
`e8` is a font marker. A leading `⌀` states a cylindrical or circular zone;
`S⌀` states a spherical zone. The decimal magnitude follows. An optional
dual-unit bracket ` [<value>]` immediately after the magnitude is accepted when
its value matches the primary magnitude converted between millimetres and inches
within half of its displayed decimal unit. The suffix symbols
`Ⓜ`, `Ⓛ`, `Ⓕ`, `Ⓣ`, and U+E002 state maximum material, least material, free
state, tangent plane, and statistical tolerance. `Ⓟ<length>` states a projected
zone. `Ⓤ<length>` states profile displacement. After a material symbol,
`⌀<length> MAX` states a maximum greater than the magnitude. `/ <length>`,
`/ ⌀<diameter>`, and `/ <length> X <width>` state a unit length, circular unit
area, and rectangular unit area. These lengths use the model length unit by
assumption when the first displayed magnitude agrees with the primary numeric
attribute. A missing first displayed magnitude or a disagreement leaves suffix
lengths unread. The second segment links to the first through `composite_of`
and uses its own symbols and datums.
Transferred suffix lengths charge `pmi.text-length-unit-assumed` on that path.

The logical fields `PTC_GTOL_DIAMETER_SYMBOL`, `PTC_GTOL_FREE_STATE`,
`PTC_GTOL_STATICAL_TOL`, and `PTC_GTOL_TANGENT_PLANE` state the corresponding
zone or modifier. `PTC_GTOL_MATERIAL_CONDITION` stores `None`, `MMC`, or `LMC`.
`PTC_GTOL_SET_BOUNDARY` and `PTC_GTOL_ALLOVER_SYMBOL` retain native modifier
names. Unknown, repeated, or conflicting suffix symbols retain the text and
charge `pmi.modifiers-unresolved` for the named segment. Unknown attribute
values retain their native value and charge the same loss. Conflicting
attributes use the first value by assumption and charge
`pmi.first-attribute-assumed`. A displayed `Ⓣ` takes precedence over a clear
tangent-plane attribute by assumption and charges
`pmi.tangent-plane-display-assumed` on that path. A tolerance with no modifier
fields has no unread modifier. A unit area transfers only after all required
lengths read.

`PTC_GTOL_ALLAROUND_SYMBOL` is a logical attribute. Integer `0` clears the
all-around symbol and integer `1` enables it for the owning tolerance frame.
`PTC_GTOL_COMP_SHARE_DTM_REFS` is a logical attribute. Integer `0` leaves each
composite segment with its own datum-reference labels; integer `1` or another
attribute type charges `pmi.modifiers-unresolved`.
`PTC_GTOL_UNITAREA_DISP_TYPE` is a text attribute. `DXD` is accepted as the
default display format; any other text retains `creo:unit_area_display` and
charges `pmi.modifiers-unresolved`, as does any other attribute type.
`PTC_GTOL_TEXT_ON_LEFT`, `PTC_GTOL_TEXT_ON_RIGHT`, and `PTC_GTOL_TEXT_BELOW`
are the formatted text placed to the left, right, and below that frame. Their
owner is the same `ref_id` and `ref_type` pair as the tolerance attributes.
They transfer as owner-linked presentation records with suffixes `:text-left`,
`:text-right`, and `:text-below`.

`Annot_Type` 8 identifies a dimension. Its neutral attributes include
`PTC_DIM_TYPE`, `PTC_DIM_NOMINAL_VAL`, and `PTC_TOLERANCE_MODE`.
`PTC_DIM_TYPE` text `Linear`, `Diameter`, `Radius`, or `Angle` names a
linear, diameter, radius, or angular dimension. The `PTC_TOLERANCE_MODE` value
`Limits` stores the bounds in `PTC_DIM_LOWER_LIMIT` and `PTC_DIM_UPPER_LIMIT`.
In a save whose `#Creo  TM` banner release is 10, they are the absolute lower
and upper bounds. In a save whose banner release is 4, they are deviations: the
lower bound is the nominal minus the lower value and the upper bound is the
nominal plus the upper value.
`+- Symmetric` stores a deviation magnitude in `PTC_DIM_TOL_VALUE`.
`Plus-Minus` stores the upper deviation in `PTC_DIM_UPPER_TOL_VALUE` and the
lower deviation with the opposite sign in `PTC_DIM_LOWER_TOL_VALUE`: a positive
stored lower value lies below the nominal. CADIR decision: a negative stored
value keeps its sign, so both deviations can lie on one side of the nominal.
Without both of these attributes, the two bounds state the deviations, and both
can lie on one side of the nominal. CADIR decision: a pair of equal values
states no tolerance and stays native, and the deviation of a limit is the
shortest decimal that gives the limit when it is added to the nominal. Length
values use
the model length unit. Angular numeric values use radians; the
`PTC_DIM_ANGULARDIM_UNIT` field selects the display unit.

A geometric tolerance's type-1 `gtol_place_ptr.id` selects a zero-based
`dim_array` slot. That dimension's `gtol_ids` includes the tolerance's
zero-based `geom_tol_array` slot. A dimension can reference several tolerances.
A type-2 placement can contain an attachment of type `25`; its `attach_id`
selects a surface.

The `geom_tol_array` header is `f8 <count> f7 <class> fb`, and `e1` fills each
leading empty slot. The first occupied slot stores a named prototype:

```text
e3 e0 00 dtl_named_item\0 e2 e0 00 dtl_item\0 e2 e0 0a name\0 [f1] <name>
e0 01 tol_type\0 [f1] <tol_type> e0 01 tol_class\0 <tol_class>
e0 01 feat_id\0 <feat_id> e0 0a value_string\0 f8 <count> <value>\0 ...
e0 00 tol_text\0 f8 01 f7 <class> fb e3 ... e0 01 owner_id\0 <slot> ...
e0 00 gtol_place_ptr\0 <placement>
```

`<name>` is `e1` or a NUL-terminated string, and `<feat_id>` is `f6` or a
compact integer. A later occupied slot stores the same leading fields
positionally:

```text
e3 [f7 <class>] e2 e2 <name> <tol_type> <tol_class> <feat_id> <values>
f8 <lines> f7 <class> fb <text> ... <text> <placement>
```

`<values>` stores one NUL-terminated `<value>` for each frame segment. It is
`f8 <count>` and `<count>` values, or values without a count that continue to
the `f8` of the `tol_text` header. `<value>` is the displayed magnitude text.
An `e8` byte can precede its UTF-8 characters. The `tol_text` array stores
`<lines>` text elements:

```text
[f1] [f7 <class>] e3 [f7 <class>] <db_type> <text_type> <text_value>\0
[f5] <txt_attrib> <txt_attrib2> <slot> <height> <width_factor>
e2 <thickness> <vertical_extent_start> <vertical_extent_end>
```

The first element starts at its `[f7 <class>]` or `e3`. `<txt_attrib>` is a
compact integer or `eb` and four bytes. All elements of a row store the same
`<slot>`. `<slot>` is the row's zero-based `geom_tol_array` slot and equals the
`Annot_Id` of its annotation element.

A named placement is `[f1|f2|f3] [f7 <class>] e3 e0 01 type\0 [f1] <type>
e0 01 id\0 [f1] <id> e0 01 attribute\0 [f1] <attribute> e0 02 coord\0 f8 03
<coord> e0 00 gtol_attach_pnt\0 <attachment>`; a positional placement is
`e3 <type> <id> <attribute> <coord> <attachment>`. `<coord>` stores three
scalars in the frame-slot lane of §9.1. `e4`, `e5`, and `e6` repeat the
preceding coordinate one, two, and three times.
`<attachment>` is `e1` when the placement has no attachment. The first
attachment of a section is named:
`e3 e0 01 type\0 [f0] <type> e0 01 attach_id\0 [f1] <id> e0 00 att_offsets\0
[f7 <class>] f8 <count> ...`. A later attachment stores the same fields
positionally: `e3 [f0] [f7 <class>] <type> <id> [f7 <class>] f8 <count> ...`.
A type-2 placement and its type-`25` attachment store the same surface
identifier.

A type-4 placement selects the `geom_tol_array` slot of the frame above it.
A type-5 placement and its type-5 attachment repeat a `dim_array` slot; an
`index` field precedes the attachment offsets. The decoder uses the selected
frame's or dimension's targets by assumption and charges
`pmi.tolerance-target-inferred`. A cyclic stack or an ambiguous slot establishes
no target. Text height, width, thickness, and vertical extents are scalar
fields, including constant tokens with replaced low bytes.

An annotation dimension's `dim_array` element stores `p_sld_info` as
`e3 [f7 <class>] <ref_type> <ref_id> ...`; the named form labels the two
fields `ref_type` and `ref_id`. `ref_id` and `ref_type` equal the `AE_Id` and
`AE_Type` of the dimension's annotation element. The `attach_ptr` chain
follows. Each link stores the attachment fields of a tolerance placement,
with a framed `att_offsets` header (`f8 <count> f7 <class> fb` for nonzero
counts), and `next_attach_ptr` stores the next link. Nested compounds inside
`att_offsets` do not carry that framed header and are not `attach_ptr` links.
An annotation dimension stores one or two links. Attachment type `25` selects
a surface and type `1` selects an edge. A single type-`25` link selects the
faces of that surface. A mixed type-`25` and type-`1` pair selects the
surface's faces and the referenced edge directly in stored order when both
resolve. Two type-`1` links that share a face select each edge's unique
unshared face; two identical type-`1` links select that edge directly, and two
distinct type-`1` links that share no face select both edges directly when both
exist in the topology. A type-`25` `attach_id` names a `VisibGeom` surface or
an `ActDatums` surface.

The `set_datum_tag_xar` named prototype stores a datum label in
`p_datum_tag_name` and a zero-based `gtol_datum_def_xar` slot in `dtm_def_id`.
A later tag row starts `e3 <attributes> <dtm_def_id> e3 [f7 <class>]
<ref_type> <ref_id>`; `<attributes>` and `<dtm_def_id>` are compact integers,
and the second compound is the positional `p_sld_info`.

The tag and definition arrays count null slots. Runs of `e1` and complete
`f7 <class>` references can separate populated rows. A populated tag's
`dtm_def_id` selects the definition slot after those null slots. This
selection applies to the first tag and to later tags independently of tag
array order. The class
reference after the prototype bounds its row by assumption. Later tag and
definition prefixes select rows only when the rows and null slots fill the
declared array. The decoder charges `pmi.datum-tag-boundary-assumed` and
`pmi.datum-definition-slot-assumed` on those joins. An unread tag row leaves
the label roster incomplete; later readable labels remain separate identities.

`p_addl_text` stores text beside a tag. Its first value is
`[f1] e3 [f7 <class>] 3e 12 <text> 00`. Later rows store two
`e3 3e 12 <text> 00` text elements: the label and the additional text. The
additional text has a separate presentation that names its datum semantic.
Unread text charges `pmi.record-unresolved` for the tag. A prototype's `p_ldr`
can replay a stored class before its leader attributes and `note_att`.

The `gtol_datum_def_xar` prototype labels `datum_type`, `datum_id`, `feat_id`,
`gtol_id`, and `p_ldr`; `p_ldr` labels `ldr_attrib` and `note_att`. A later
definition row starts `e3 <datum_type> <datum_id> <feat_id> <gtol_id>
e3 <ldr_attrib> <note_att>`, where the three identifiers are `f6` or compact
integers. `note_att` stores the attachment fields of a tolerance placement:
named in its first occurrence, then `e3 [f0] [f7 <class>] <type> <attach_id>`.
Attachment type `25` selects a surface. Type `5` selects a `dim_array` slot.

The `Notes` section owns the counted `notes` array. An empty `Sld_Notes`
section without a `notes` field (`e0 00 Sld_Notes 00 e3 f1`) holds no note
rows. A `notes` array section closes with `f2` or `f3` immediately before the
section terminator `#\n` (or with the last `f3` otherwise). Its first populated
row labels `dtl_named_item.dtl_item.name`, `type`, `attr_arr`, and
`note_text.wrap_width`, `origin_line`, and `line_array`. Later rows replay
these fields positionally. Each line has a counted `text_array`. Text type
`12` stores literal characters, `10` a displayed dimension value, `2e` a
displayed parameter value, `81` a parameter-note text run followed by its
`owner_id`, `823` a tolerance frame, `845` a
geometric-characteristic symbol, and `86` the line end.
Type `823` separates frame cells with U+0001, `|`, and U+0002. One leading
`e8` is a font marker. Line boundaries supply line feeds. Text type `10`
stores its `dim_array` slot after the text attributes. Text elements that carry
`txt_attrib` can also carry an inline `00 0c 98` or `00 0c 9a` height scalar
immediately before `format_info`, and text elements without a height field can
proceed directly to `format_info`. The trailing text
format stores the vertical extents.

An annotation element of type `44` selects its zero-based `notes` slot.
A slot selected by more than one note element has unresolved ownership.
Note rows without a selecting element, including type-2 tolerance
presentations, charge one `pmi.note-owner-unresolved` that lists their
slots. The neutral
`PTC_NOTE_TEXT` attribute can stop after 79 bytes. Text at or beyond that
length uses prefix agreement by assumption; a displayed dimension reference
also uses prefix and slot agreement by assumption. These joins charge
`pmi.note-text-assumed`. A matching `Notes` row supplies the full text and
leader. Complete literal text requires equal words after whitespace folding. The attribute flattens line
breaks to spaces and encloses formatting in `{<number>:<content>}`, `@[`,
and `@]` marks. A conflicting row leaves the attribute text in place and
charges `pmi.note-text-unresolved` for the owner. A missing or unread row
retains the readable attribute text. Incomplete or unexpanded text charges
`pmi.note-text-unresolved`. Unread dimension owners do not establish text
agreement with an attribute that names dimensions.

`note_ldr` stores `e3 <ldr_attrib> <note_att>`. A free note has `note_att`
type `0b`, followed by `attach_id`, `view_id`, a point, and four private
attributes. One `ldr_paths` row has an `end_att` attachment. Its type `1`
names an edge; type `25` names a surface. A stored edge remains an edge target.
The unique face of a surface is a target by assumption and charges
`pmi.note-target-inferred` only when transferred. Unread, multiple, or
unresolved leaders charge `pmi.note-target-unresolved` for the note.

`&ad<n>` in annotation text names zero-based `dim_array` slot `<n>`.
The slot joins only annotation elements of type `8` in the owning section.
Other annotation types can use the same slot number. Duplicate type-8
elements select no dimension. A note's presentation names the dimensions
that its text displays. A dimension text that displays other dimensions has
a callout presentation that names itself and those dimensions; its formatted
text remains in `creo:dim_text`. A final numeric reference in complete text is readable; an
incomplete formatting group or a reference cut at the attribute limit has no
complete final token. Unresolved references charge
`pmi.associations-unresolved` for the owner.

An annotation element of type `4c` selects a symbol. `PTC_SYMBOL_NAME` retains
its definition name in `creo:symbol_name`. Its presentation states the symbol
form. Unread definition geometry and leaders charge `pmi.symbol-unresolved`
and `pmi.note-target-unresolved` for the owner.

### 8.10 Feature records in version 11

A version 11 timeline lists the stored operations in their order. A feature
that has `AllFeatur` rows and no stored operation follows the last operation
whose row precedes its first row. A datum plane or geometry generator with
neither a row nor an operation precedes them, and a curve relation, which
names no feature, follows them. The order of a timeline that lists a feature
without a stored operation beside another feature is inferred.

A recipe states that a sweep adds or removes material. That an adding sweep
starts a body or joins one follows from the features before it (§6), so the
Boolean `NewBody` or `Join` of a sweep is inferred.

A class-926 feature owns the section its row holds. A section no class-926 row
holds belongs to the one feature whose operation names it as its profile. Else
it belongs to the feature its definition record names, where no other
definition names that feature and its operation names no section. A section
that none of these places is the sketch of a feature without a name, in the
unordered group `creo:model:sections#root`.

A class-949 datum curve feature that its definition record makes the owner of
exactly one section is a sketch feature of that section, where no other
feature uses the section. It keeps its identity, its name, and its place in
the timeline. Its parents, its other stored values, and its recipe are the
options and settings of the sketch. A class-949 feature with no section, with
more than one section, or with a section that another feature uses is a native
operation of kind `creo:949` and charges `feature.datum-definition-unread`.

A class-`1242` row whose identifier owns a positional `MdlRefInfo` list has
model-feature identity even without materialized geometry or a stored name.
Its leading identity can use the packed three-byte form. The row marks a
designated area. Every curve of that feature
bounds only surfaces owned by the feature. One class-`214` generated-entity
entry with state `00` relates its new surface to a surface of another feature.
A missing or ambiguous relation leaves the face unread. The operation is
native `creo:designated_area`. Its options retain the face and new surface ids.

The entries of the positional `MdlRefInfo` lists of the feature supply the
operands. Only a list that holds its stored count supplies them.
Type `180`, attribute `00`, names a sketch loop;
type `62`, attribute `08`, names a curve of the loops. Distinct entries from
one sketch state `creo:sketch_loop_feature`, `creo:sketch_loop_ids` and
`creo:sketch_loop_curve_ids` in stored order. An unlisted sketch feature is
retained as its integer id. A missing face or loop operand charges
`creo/feature.class-operands-unresolved`. A curve that bounds another
feature's surface leaves the whole row on the previous native path.

Class-only rules run after all existing name, recipe and datum rules. They
use the existing timeline listings and sketch joins. A class-`932` row with
owned surfaces states imported stored geometry. A retained body belongs to
that import only when every face of the body has one surface owner and that
owner is the import. A missing wholly owned body remains unread.

A class-`962` row with exactly one state-`00` class-`214` entry states a face split.
The source of that entry must resolve to one surface of another feature
and its new surface belongs to this feature. Type-`5`, attribute-`00` references,
when present, must name only the source surface. A curve of the split bounding
both surfaces establishes that both face pieces remain. Assumption: the only
type-`3`, attribute-`00` reference supplies the dividing sketch, through the
existing unique feature-section join. This path charges
`creo/feature.divide-tool-inferred`. An absent sketch, unread target selection
or unread kept pieces charge `creo/feature.class-operands-unresolved`.

A class-`1266` row with the same surface relation states an unresolved split.
Its face and new surface ids remain in native options. The region boundary
remains unread. A class-`920` row with owned surfaces states a rib. Its profile
uses the existing unique section join; thickness, material side and growth
remain unread. These incomplete operands charge
`creo/feature.class-operands-unresolved`. A class-`1234` row can use its
reference-list owner for model identity. A class-`1234` feature that owns no
visible or nonvisible surface, curve or generated surface table states an
annotation tree node. A failed class condition keeps the previous native operation.

A class-`1070` row with exactly one owned cylinder of boundary type `01`
states a cosmetic thread with `modeled = false`. Assumption: the two external
type-`5`, attribute-`00` surface references supply the threaded cylinder and
start plane by their surface kinds. This path alone charges
`creo/feature.thread-faces-inferred`. Other reference sets leave the faces
unread. The feature-owned `LargeText` symbol set starts with
`<feature> 03 e1 00`, an optional class reference and a counted symbol array.
A symbol row stores `<name> 00 27 <flags> e3 <value-class>`. Classes `32` and
`35` store real and logical values, with optional named or positional class
references before the value. Token `0e` in this real-value lane stores one
half. One complete set with distinct names supplies `MAJOR_DIAMETER`,
`MINOR_DIAMETER` and `PITCH` only when `METRIC` is true and the model unit is
millimetres. Only positive finite lengths transfer. Other units or incomplete
sets leave these lengths unread. Hand, length and standard remain unread and
charge `creo/feature.class-operands-unresolved`.

A native operation has the kind `creo:<schema class>`. Without an established
class the kind is the family of the stored display name, else `creo:feature`.
The kinds `creo:annotations`, `creo:cross_sections`, `creo:solid_bodies`,
`creo:surface_bodies`, `creo:merge`, and `creo:stored_geometry` are nodes and
operations that the rows identify otherwise.

The stored values that have no field in the operation are its native options
under Rule N case (a). The options of a sketch feature are its sketch's. A name
that occurs more than once has the list of its values in row order.

| Native option | Value |
|---|---|
| `creo:parents` | The features the rows name as parents that precede the feature and that no other operand names. |
| `creo:section` | The section the feature's definition record holds, where no operand of the operation names it. |
| `creo:choice.<label>.<field>` | The value of a feature choice field. |
| `creo:affected_geometry_ids`, `creo:affected_edge_ids`, `creo:affected_quilt_ids`, `creo:contour_ids`, `creo:strong_parent_feature_ids`, `creo:parent_feature_ids` | The id list of the row field. |
| `creo:replay_affected_geometry_ids`, `creo:replay_affected_edge_ids` | The id lists of a replayed affected-id row. |
| `creo:replay_geometry_extent`, `creo:replay_edge_extent` | `explicit`, or `inherited` where the row repeats the preceding list's length. |
| `creo:surface_merge_replay_affected_geometry_ids`, `creo:surface_merge_replay_affected_edge_ids`, `creo:surface_merge_replay_affected_quilt_ids` | The id lists of a replayed surface-merge row. |
| `creo:surface_merge_replay_geometry_extent`, `creo:surface_merge_replay_edge_extent`, `creo:surface_merge_replay_quilt_extent` | The extent of each list, as above. |
| `creo:loop_restore.direction`, `creo:loop_restore.direction2` | The stored direction code. |
| `creo:revolution_extent` | `full_turn`, where the operation states no angle. |
| `creo:generated_entities` | For each entity table, its entries that name a section entity, each as the list of entity id, section entity id, and entry class. |
| `creo:schema_class` | The feature's selected schema class. |
| `creo:row_classes` | The schema classes stated by the feature's rows. |
| `creo:faces` | The faces a surface merge names. |
| `creo:bore_axes` | Each axis of a hole, as a point and a direction. |

The `creo:recipe` source setting keeps the admitted recipe's stored name.

A recipe parent is in `creo:parents` even where an operand also names the
feature. Where the stored order puts a parent after its feature, the
`creo:parents` selection is anchored at the current state after the timeline.

### 8.11 General tolerance record

The `tol_default_ptr` object holds the tolerances of the dimensions that state
no tolerance of their own. A model stores it at most once. A legacy ASCII model
stores it in its `Solid` object or in the `Sld_BasicData` object of its
`BasicData` section. A binary model stores it in its `BasicData` section. A
null object states no record. A drawing can store the object in its `draft_ptr`
object. That object is not a model's record.

| Field | Value |
|---|---|
| `type` | `10` |
| `value` | Seven linear deviations, in model length units. |
| `ang_value` | Seven angular deviations, in degrees. |
| `lin_digits`, `ang_digits` | Seven integers each. An older record omits the two fields. |
| `standard` | `0` for no standard, `1` for ISO 2768. An older record omits the field and the next one. |
| `iso_tol_tbls_ptr` | The ISO tables, or null. |

Entry `n` of an array is the symmetric deviation of a dimension with `n`
decimal places. A zero entry states no deviation.

In a binary record each array is `f8 07` and its elements. An element of
`value` and of `ang_value` is one scalar of the attribute real lane (§8.9).
An element of `lin_digits` and of `ang_digits` is one compact
integer, and `f6` is none. `e4`, `e5`, and `e6` repeat the preceding element one, two,
or three times. `e7 <count>` repeats the preceding element `count` times. The
record opens with `e3`, and one framing byte `f1` can precede the `e3` or the
null token `e1`. Its fields follow in the order of the table, each with its
named header:

```text
e0 00 tol_default_ptr\0 [f1] e3
e0 01 type\0 0a
e0 02 value\0      f8 07 <elements>
e0 02 ang_value\0  f8 07 <elements>
e0 01 lin_digits\0 f8 07 <elements>
e0 01 ang_digits\0 f8 07 <elements>
e0 01 standard\0   <byte>
e0 00 iso_tol_tbls_ptr\0
```

A null `iso_tol_tbls_ptr` is `e1`. A present one opens with `e3` and the header
`e0 01 class\0`. The class `f6` is no class. The legacy ASCII form of no class is
`-1`.

The ISO tables hold the integer `class` and the object `p_general`. `class` is
the zero-based class in force: fine, medium, coarse, or very coarse. The value
`-1` is no class. `p_general` is the table of linear deviations. It holds
`unit` and `range_unit`, which are `11` for millimetres, and the array `class`
of five rows. Each row holds the array `class_array` of eight cells, and each
cell holds the array `tbl_entr` of two values. The first row holds the lower
and the upper limit of each nominal range. Each other row holds the upper and
the lower deviation of one class for each range. An empty cell holds two zeros.

A user can edit the table. The decoder states the class only where `unit` and
`range_unit` are `11`, the eight ranges equal the ranges of ISO 2768-1 table 1,
and the cells of the class equal the cells of that table. A cell is stored as a
rounded binary fraction, so a difference of 1e-12 mm or less is equality.

The decoder states the record as the `general_tolerance` of the model's
definition:

- The angular rule is `ang_value` by decimal places, in radians.
- The linear rule is the class in force where `standard` is `1` and a class is
  set. It is `value` by decimal places, in millimetres, where `standard` is `0`,
  where `standard` is `1` and the class is no class, and where a legacy ASCII
  record omits both `standard` and `iso_tol_tbls_ptr`.
- An array with no entry other than zero states no rule.

`product.general-tolerance-unresolved` reports each part that the record stores
and the decoder does not state: a record whose `type`, `value`, or `ang_value`
does not read, or that occurs more than once; an array with a negative entry; and
a linear array in a model whose length unit is unread. It also reports a linear
rule that does not read, and the angular rule stays stated. Such a rule has a
`standard` that does not read or is not `0` or `1`, a `standard` of `1` with a
null `iso_tol_tbls_ptr` or a class that does not read, a class table that is not
ISO 2768-1 table 1, or a class in a binary record. A `standard` that is absent
where `iso_tol_tbls_ptr` is present does not read.

### 8.12 Stored material, mass, units, and parameters

`BasicText` stores `gen_mass_prop_data`, `p_leg_dens_data`, `material_arr`,
and `unit_arr`. The density fields are `density`, `init_dens`, `rel_density`,
and `init_rel_dens` in `gen_mass_prop_data` or `p_leg_dens_data`.
Fields of the same names in other objects do not state the part density.
`mat_name_ptr` names the part material. Empty text and
`PTC_SYSTEM_MTRL_PROPS` identify no physical material.

`p_calc_obj_mp` holds `revnum`, `mass`, `volume`, `aver_density`, `surfarea`,
`cg`, and `inertia`. A scalar measure is an object with integer `attr` and real
`value`. A repeated measure uses its stored field references. The earlier
`mass_prop_ptr` layout stores its density and scalar measures directly;
`vrevnum` is its volume revision. A null revision and zero values state no
calculated result, and nothing transfers. A revision that is not null, or a
measure that is not zero, states a result. How the file marks a result as current
is not known (open item PP-4071). The decoder leaves such a result out and charges
`metadata.record-unresolved`.

`unit_arr` is an object array. Each row has integer `type`, real `factor`, text
`name`, and integer `unit_type`. Kinds 0, 1, and 2 identify length, mass, and time.
The first row labels its fields. Later rows use field references and field
successors. `p_unit_info` follows the array. The unit name states the unit;
the stored factor is not used. Recognized time unit names are `SECS` and `HOURS`.
An unknown name charges
`metadata.unit-unresolved`. No scale is selected from an unknown name.

In legacy ASCII files whose `BasicText` section carries the `@Sld_BasicText`
object tree instead of the binary field-linked stream, the decoder reads the
same fields from the parsed persistence tree. In `assem_mass_prop_ptr`,
`mass_prop_ptr`, and `p_calc_obj_mp`, a revision value of `-1` is the unset
sentinel; any other revision or any nonzero measure states a calculated result.
When `p_unit_info` is absent from a legacy ASCII `Sld_BasicText` record, a
`unit_arr` with kinds `0` and `1` (length and mass) is complete and leaves the
time unit unset.

The reading of `init_dens = 1` as a set absolute density is an assumption. It
requires `init_rel_dens = 0`, zero relative density, a positive finite density,
and understood length and mass unit names in a complete unit record. This path
charges `metadata.density-flag-assumed`. Density converts from the named mass
per cubed named length to kilograms per cubic millimetre. Another density state
gives no density and charges `metadata.record-unresolved`, unless all four fields
are zero. The mass and time units of the definition follow understood unit names
in a complete unit array. A partial array supplies no mass or time unit. The
principal length unit takes precedence over the array length unit.
An unnamed density applies to the part definition only with a stored single-body
count. A material name that is not UTF-8 or contains only whitespace names no
material and charges `metadata.record-unresolved`.

`NeuPrtSld.attributes` assigns a body material with `PTC_ASSIGNED_MATERIAL`,
`ref_type = 98`, and `ref_id` equal to the body's stored identifier.
`PTC_MASTER_MATERIAL` as the value refers to `mat_name_ptr`. The body identifier
joins through the `srf_array` owner and the admitted face, shell, and region.
The byte image `f5 <high> <low>` of a surface owner uses the compact integer
`<high> <low>` as its attribute identifier. Every admitted face of the body must
have one unambiguous owner, and one identifier must name one body. A missing,
repeated, or conflicting assignment receives `metadata.record-unresolved`.
The part material remains unassigned without this join, including a multibody
part with no stored identifier.

`LargeText.relsymdata` stores the symbol sets in one of two layouts.
`rsd_main_tbl` holds the integer `size` and one `p_set` object for each set. The
earlier `relsym_set_arr` is an object array that holds the sets; a null slot counts
as one set. A set has `id`, `type`, `name`, `ui_order_fixed`, `symtbl`, and optional
`alt_symtbl`. Set type 2 is the part and has a null `id`. Set type 3 is a feature,
and `id` is its feature identifier.
Each symbol row has `name`, `sym_class`, `attr`, current `value`, `bak_val`,
`description`, and restriction data. The current value's types are hexadecimal
`32` for real, `33` for text, `34` for signed integer, `35` for logical 0 or 1,
and `3a` for unset. `sym_rstr.unit_id` belongs to the current value;
`sym_bak_rstr` belongs to the backup.

A field label is `e0 <type> <name> 00`. Fields are numbered from one in stored
order. An explicit `f7 <number>` selects that field. A value without a label or
reference uses the successor of the preceding field from its previous use.
Label types 0, 1/5/9, 2, and 10 select objects, integers, reals, and text.
Objects use `e1` for null and `e2` or `e3` for open. An object array is
`f8 <count> [f0] f7 <field> fb`. Scalar arrays use `f8 <count>` or matrix
`f9 <rows> <columns>`; later scalar arrays inherit their count. Numeric
`e4..e6` repeat the previous value one through three times; `e7 <count>` gives
a repeat count. Object-measure matrices use `f9 <element-count> <columns>`.
Markers `f0..f3` and `f4 <count>` close record levels.

A complete symbol table satisfies the set `size` and each table's slot count.
It ends at `rsd_shared_tbl`, `rsd_nosync_tbl`, or `restrict_table`. An unread
symbol layout uses the neutral attribute table and reports the unread layout.
In the neutral table, `ref_type` 2 with a null `ref_id` is the part, and `ref_type`
3 is the feature `ref_id`.

A symbol is a design parameter when its set is the part or a feature, its row is
in `symtbl`, its `sym_class` is 39, and its name is not empty. A symbol of the part
must also have an `attr` with none of the bits `0x00088000`. The program adds
symbols of its own to the part, such as calculated properties and import checks.
That the table, the class, and these bits separate them from the parameters that a
person adds is an assumption (open item PP-4072), and the path that leaves a symbol
out charges `metadata.parameter-origin-assumed`. A name is not a criterion: a
symbol whose name starts with `PTC_` is a parameter when its fields state one. The
neutral table does not store these fields. Its `designated` value is not a
substitute, because a parameter of the author can have the value 0. All part and
feature rows of the neutral table are therefore parameters.

A part parameter has the part as its owner and its `symtbl` slot as its position. A
feature parameter has its feature as its owner; the values of a thread or hole
table are in this group. A row is left out with `metadata.record-unresolved` when
its set has another type, the model does not hold its feature, its name is empty or
is not UTF-8, or its owner already has a parameter of that name.

A row with no `unit_id` states a number with no unit. The `unit_id` values 0 and 8
are read as inch and millimetre. This is an assumption with
`metadata.parameter-unit-assumed`: the section does not name its unit identifiers.
Another identifier, an unknown unit name in the neutral table, and an empty unit
name in the neutral table give a parameter with the stored number, no quantity, and
`metadata.unit-unresolved`. Text uses strict UTF-8. A value or a description that
does not decode leaves its parameter without it and charges
`metadata.record-unresolved`. When the part has more than one set, the slots give
no common order: its parameters have no position, with the same charge.

`relset_code_tree` holds the relations of a set. An operand has `own_id`,
`own_type`, and `sym_id`; `sym_id` is the slot of the symbol in the set that the
owner fields identify. The relation text is not read into the parameter. A
parameter that the tree of its own set names keeps its stored value, has an unread
expression, and charges `metadata.record-unresolved`.

Each reason charges one loss for a file, with the number of rows.

### 8.13 Datum definition rows

`FeatDefsDtm` contains the tables `feat_defs_923`, `feat_defs_926`, and
`feat_defs_931`. A table opens with `e0 00 <name> 00 [f2] f8 <count> f7
<class> fb e3`. The first plane row names `id`, `symbol_key`, `model_type`,
`group_info_ptr`, `place_rec_ptr`, `local_sys`, `own_ref_id`, `orient`,
`place_instruction_ptrs`, and `trf_arr`. The model type is 2. The instruction
array declares its element class and attribute count. The transform array
declares its element class. Subsequent rows use these classes. Named schema
fields establish the classes
and attribute count independently of the first plane's values. Each row is
bounded before its values read. An unread row retains its feature ownership
and reports `feature.datum-record-unread`; independent rows still read.
Repeated tables and invalid counts report the same loss. Instruction boundaries
found through an unread pick payload are an assumption and report
`feature.datum-record-boundary-assumed` on that path only.

A positional row stores its feature identifier, `f6 02`, its group reference,
`[f1] [f7 <class>] e3`, twelve local-system scalars, an optional reference
identifier, an orientation integer, and the instruction array. An instruction
stores its type, scalar offset, dimension identifier, reference identifier,
two geometry identifiers, two member numbers, attributes, and a pick array.
The first geometry identifier names the parent. The second names the datum.
Null identifiers use `f6`. Scalars use the frame scalar lane, with the
additional constants `05` (the negative value adjacent to minus one toward
zero), `0d` (one quarter), and `0e` (one half). Scalar repeats must fit the
owning field. The `eb` form stores the first four big-endian IEEE bytes and
supplies four trailing zero bytes.

The first nine local-system scalars form a matrix whose columns are the x,
y, and z axes. The last three scalars are the origin. Transform type 11
repeats a plane frame. The two copies must agree. The frame must be finite,
unit, orthogonal, and right-handed. Types 98 and 535 require a different
placement rule.

Types 513, 514, and 515 define the principal YZ, XZ, and XY planes. Their
frames use cyclic permutations of the model axes and origin zero. Type 503
places a plane at its signed scalar distance along its parent's normal and
keeps its parent's axes. Type 509 places a plane on its parent with its
normal multiplied by the scalar sign. Type 510 aligns the plane's y axis
with a second parent's signed normal. Type 511 aligns its x axis instead.
The origin is the second parent's origin projected onto the first plane.

A construction states these relations only when the complete result agrees
with the stored frame. A complete construction-geometry placement takes
precedence over a conflicting definition frame. A disagreement retains that
stored place, replaces construction inputs with one unread input, and reports
`feature.datum-sources-differ`. A parent
must be a unique earlier datum with a valid frame and an unambiguous geometry
identifier. Its feature must project as a datum plane. Visible and hidden
construction-geometry frames have the same precedence. A parent with
conflicting construction geometry gives no live link. An identifier that also
names a surface of another feature gives no live link.
An unread relation or parent reports
`feature.datum-definition-unread`. Stored distances remain literal values;
parameter bindings require a separate dimension association. An instruction
with a dimension identifier keeps its construction unread until that
association is read. An instruction with a nonnull reference identifier
requires a qualified-reference rule and also remains unread.

A `feat_defs_926` row defines a datum axis. Its z column gives the signed
axis direction. Transform type 8 repeats its frame. Type 703 places the
axis in a parent plane. Both its origin and its direction must satisfy the
plane equation, and its scalar offset must be zero. Type 702 places it on a parent cylinder axis. The lines
must agree in direction up to sign and have zero radial separation. Its scalar
offset must be zero. The
result direction remains the stored z column. All instructions must name the
same output geometry identifier. A complete axis construction
uses one type-702 input or two type-703 inputs on distinct nonparallel planes.
One incidence plane leaves the direction and in-plane position underdefined.
A missing or conflicting
parent leaves the construction unread and retains the stored line.

A `feat_defs_931` row stores points in instruction groups of five:
801, 48, 48, 803, 803. A type-7 transform with index `i` stores point `i`
in its origin. The row frame repeats the last point transform. Transform
arrays can retain trailing transforms of removed points; the instruction
count gives the active point count. Point positions transfer when the row
and last transform agree. Type 801 names a support plane, type 48 stores a
signed distance, and type 803 stores a support parameter. An unchecked
support or parameter leaves the point construction unread with
`feature.datum-definition-unread`.

`ActEntity` stores `act_feat_ents`, one group for each feature with active
entities. A group head stores `e2 <feature> <datum id> <revision>`. The datum
identifier is `f6` for a group that holds no datum plane. The first entity of
such a group is named or positional. The named form is `e0 00 entity_ptr(<kind>)
00 e3 e0 01 id 00 <entity> e0 01 type 00 <type>`. The positional form is
`[f7 <class>] e3 <entity> <type> e2`. Type 1 is a point, 11 a line, 18 a
coordinate system, and 41 a composite curve. The first group of the array names
its head fields.

An `ActEntity` point group opens with `e2 <feature> f6 <integer> [f7 <class>]
e3`. Each point stores its entity identifier, `01 e2 02`, an optional class,
an integer, three position scalars, `f6 <feature> e3 21`, its name and NUL,
`01 00 18 e5`, an optional class, and `<feature> 10 10 e2 10`. Rows continue
with `[f1] [f7 <class>] e3`. The group ends at `f2` or `f4`. Its entity
identifiers must match the feature's class-532 entity entries. Duplicate
groups or identifiers leave the group unread. An independent complete group
can supply positions when a definition table is unread. Disagreeing point
sources retain the entity positions and report `feature.datum-sources-differ`.

`ActEntity` names coordinate systems with `entity_ptr(coord_sys)`. The
record stores `id`, type 18, `gen_info`, `color`, `sys_type`, `ref_csys_type`,
`radius`, `local_sys`, `length`, `disp_flags`, and `feat_id`. A complete
`local_sys` has the shape `f9 04 03` and exactly twelve scalars. `feat_id`
identifies the coordinate-system step independently of its displayed name.
A positional record follows a group head as `[f7 <class>] e3 <id> 12 e2
<color> <sys_type> <ref_csys_type> <radius> <local_sys> <length> <disp_flags>
<feat_id>`. `f1` and `f7 <class>` can precede each of the first three fields.
Its `feat_id` must equal the feature of the group head.
The first three triples are read as axes and the last as origin. This axis
order is an assumption when transposition changes the matrix; that path
reports `feature.coordinate-system-axes-assumed`. A nonunit, nonorthogonal,
left-handed, or incomplete entity frame is unread. A single unread entity
frame permits an independent complete definition frame. Duplicate entity
records state no frame. A unique entity frame takes precedence over a
conflicting feature-definition frame and reports `feature.datum-sources-differ`.
When no complete unique entity frame is present and at most one entity
record is present, an already resolved definition frame remains placed under
its definition's frame rule.
Translation and rotation inputs remain unread with
`feature.datum-definition-unread` until their parent references are read.

A placed datum uses the model length unit. If that unit is unread, the
millimetre scale is an assumption with `geometry.length-unit-assumed`.
Unplaced datums use no inferred length scale. Coverage counts and unplaced
losses use the projected datum value.

## 9. Assembly component table

The second token of the `#UGC:2` header line is the model kind: `PART`,
`PART/SHEETMETAL`, `ASSEMBLY`, or `DRAWING`. Assembly and drawing files use
the container, section directory, and layout discriminators of a part file.

The `NeuAsmSld` section of an assembly stores the component table in the named
field `e0 00 members\0`. The table places each component of the assembly. One
`NeuAsmSld` section holds at most one `members` field.

```text
e0 00 members\0 f1 f8 <count> f7 <element> fb e3
<row 1> [f1 f7 <element>] <terminator>
<row 2> <terminator>
...
<row count> f4
```

`count` and `element` are compact integers. `count` is the number of rows.
The first row may repeat `element` after its values; a following row may carry
the same repeat. Saved assemblies often omit it. Where the repeat is present,
it names `element`. The terminator `e3` follows each row except the last. The
terminator `f4` follows the last row.

The first row stores its fields as named records in this order:

| Field         | Header                | Value                                         |
| ------------- | --------------------- | --------------------------------------------- |
| `id`          | `e0 01 id\0`          | Compact integer. Component identifier.        |
| `type`        | `e0 01 type\0`        | One byte. `01` is an assembly, `02` a part.   |
| `name`        | `e0 0a name\0`        | NUL-terminated UTF-8 child model name.        |
| `family_name` | `e0 0a family_name\0` | NUL-terminated UTF-8 family name.             |
| `tha_ref`     | `e0 00 tha_ref\0`     | `e1`, the null value. Saved assemblies omit the field. |
| `e1`          | `e0 02 e1\0`          | `f8 03`, then three frame slots.              |
| `e2`          | `e0 02 e2\0`          | `f8 03`, then three frame slots.              |
| `e3`          | `e0 02 e3\0`          | `f8 03`, then three frame slots.              |
| `origin`      | `e0 02 origin\0`      | `f8 03`, then three frame slots.              |

The decoder reads only the null `tha_ref` value, when the field is present.

Each following row stores the same values in the same order without the
named-record headers and without the `f8 03` array openers:

```text
<id> <type> <name>\0 <family_name>\0 [e1] <twelve frame slots>
```

The `e1` null reference may be omitted, as saved assemblies do.

When `family_name` equals `name`, the row references the child model file
`<name>.asm` for type `01` or `<name>.prt` for type `02`.

A `NeuAsmSld` section can also carry `ConfigName` attributes keyed by the
component identifier: each `e3 ConfigName\0 e2 33 <value>\0 <ref_id>
<ref_type>` record has compact integer owner fields. A row whose `ref_type` is
`0x027b` names a component-owned attribute; the transfer keeps `name` as the
occurrence name and records `value` as the occurrence's named configuration.
The meaning of this attribute and of `ref_type = 0x027b` is open item AS-06,
and attaching such a value charges `assembly.configuration-name-assumed`.

`e1`, `e2`, and `e3` are the child x, y, and z axes in assembly coordinates.
They form an orthonormal frame, which is left-handed for a mirrored component.
`origin` is the child origin in
assembly coordinates and uses the assembly length unit. The placement maps a
child point `p` to `origin + p.x * e1 + p.y * e2 + p.z * e3`. This is the
solved placement of the component; the table does not store the placement
constraints.

The key of the occurrence that a row places holds the row's `id`. When an
earlier row stores the same `id`, the key also holds the offset of the row.

A row whose frame is not a rigid placement is given up by the id of
the occurrence that it places. When a row does not match the row grammar, the
reader gives up the bytes from that row to the end of the section as a
`component-rows` part (§10). When a `NeuAsmSld` section holds a `members`
field whose table the reader does not transfer, the reader gives up the bytes
from that field to the end of the section as a `component-table` part (§10).
This covers a field that opens no table array, a section with more than one
`members` field, and a table in each of two or more `NeuAsmSld` sections.

### 9.1 Frame slots

All frame slots use one scalar lane. A value is an IEEE-754 double in
big-endian byte order. Each token fills one slot, except a repeat token.

| Bytes                       | Value                                                                                         |
| --------------------------- | --------------------------------------------------------------------------------------------- |
| `04`                        | `3fef ffff ffff ffff`, the largest double below one.                                          |
| `0f`                        | `1.0`                                                                                         |
| `10`                        | `-1.0`                                                                                        |
| `18`                        | `0.0`                                                                                         |
| `<n> <c> <b...>`, `n` `00..02` | The constant that `c` selects (`04` one below one, `0c` 0.1, `0f` 1.0, or `10` -1.0) with its last `n + 1` bytes replaced by the `n + 1` bytes `b...`. |
| `e4`, `e5`, `e6`            | One, two, or three copies of the preceding slot of the same run.                              |
| `19..4a`                    | Lattice form.                                                                                 |
| `4b..df` except `a4`        | Signed DICT form.                                                                             |
| `a4 b0 .. b5`               | `bf c0 b0 .. b5`                                                                              |
| `ea b0 b1 b2`               | `b0 b1 b2 00 00 00 00 00`                                                                     |
| `eb b0 b1 b2 b3`            | `b0 b1 b2 b3 00 00 00 00`                                                                     |
| `ec b0 .. b6`               | `b0 .. b6 00`                                                                                 |
| `ed b0 .. b7`               | `b0 .. b7`                                                                                    |
| `ee b0 b1 ff`               | `b0 b1 ff ff ff ff ff ff`                                                                     |

A run is the three slots of one named array in the first row, or the twelve
slots of one following row. A repeat token has no value at the start of a run.

The lattice `19..4a` has five forms for each leading byte. Prefixes `19..31`
select the leading bytes `3c..40`, and `32..4a` select `bc..c0`. For a prefix
`p` with base `b` (`19` or `32`) and first leading byte `L` (`3c` or `bc`), the
leading byte is `L + (p - b) div 5` and the form is `(p - b) mod 5`:

| Form | Bytes after the prefix | Double                      |
| ---: | ---------------------- | --------------------------- |
|    0 | `t1 .. t7`             | `lead t1 .. t7`             |
|    1 | `x y`                  | `lead x y y y y y y`        |
|    2 | `x y`                  | `lead x y 00 00 00 00 00`   |
|    3 | `x y z`                | `lead x y z 00 00 00 00`    |
|    4 | `t1 .. t6`             | `lead t1 .. t6 00`          |

A signed DICT prefix `p` selects the first two bytes `H` of the double. Six
tail bytes follow the prefix.

| Prefix   | `H`         |
| -------- | ----------- |
| `4b`     | `3fb0`      |
| `4c`     | `3fb1`      |
| `4d`     | `3fb5`      |
| `4e..53` | `3f72 + p`  |
| `54..57` | `3f73 + p`  |
| `58..59` | `3f74 + p`  |
| `5a..a3` | `3f75 + p`  |
| `a5..a6` | `bf2b + p`  |
| `a7..b2` | `bf2c + p`  |
| `b3..cf` | `bf2d + p`  |
| `d0..dc` | `bf2e + p`  |
| `dd`     | `bf2f + p`  |
| `de..df` | `bf32 + p`  |

Every frame slot is finite.

### 9.2 Legacy component features

A legacy ASCII assembly stores each component as a feature. The feature list is
the set of `first_feat_ptr` and `next_feat_ptr` objects directly below the root
`Sld_Features` object, or below the root `Solid` object where the file holds no
`Sld_Features`. A feature with `feat_type_ptr.type = 1000` places a component
and holds one `dat_ptr(comp_data)` object:

| Field                                | Type | Value                                          |
| ------------------------------------ | ---: | ---------------------------------------------- |
| `id`                                 |    1 | Component identifier.                          |
| `indep_attributes`                   |    1 | Bit 0 is set for an active component and clear for a suppressed component. |
| `place_rec_ptr.local_sys`            |    2 | `[4][3]` placement matrix.                     |
| `dat_ptr(comp_data).model_ptr.object_type` | 1 | `1` is an assembly, `2` a part.              |
| `dat_ptr(comp_data).model_ptr.name`  |   10 | Model reference.                               |
| `dat_ptr(comp_data).placed_flag`     |    1 | `1` for a placed component.                    |

The model reference is `<name>` or `<instance><<generic>>`. The first form
names the child model file. The second form names an instance of the family
table of the model `generic`: the occurrence references the model file of
`generic` and has `instance` as its configuration.

The first three rows of `local_sys` are a rotation or mirror matrix in row-major
order, and its columns are the child x, y, and z axes in assembly coordinates. The
fourth row is the child origin in assembly coordinates. For the slots
`s0 .. s11`:

```text
e1 = (s0, s3, s6)   e2 = (s1, s4, s7)   e3 = (s2, s5, s8)
origin = (s9, s10, s11)
```

The placement then follows the rule of the `members` table. The occurrence key
and the rejection of a frame that is not a rigid placement also follow
that table.

A component whose `placed_flag` is not `1` transfers as an occurrence without a
placement, and the reader reports `assembly.member-table-unread`. The reader
reports the same code for each component feature whose identifier, type, name,
`placed_flag`, or frame does not read; its occurrence does not transfer. The
legacy persistence records retain each such value. A generic that is itself an
instance leaves the prototype unresolved.

## 10. Given-up records and strict floors

The decoder gives up a part or a record (CADIR §3.3) in these cases. Each
give-up is one entry.

| Part or record | Case | Cause |
|---|---|---|
| `compressed-section` part | The LZW code stream is not valid, the output length differs from the TOC expanded-length field, or the expansion of a legacy stream does not start with the header of its directory entry (§1). | `record.unreadable` |
| `compressed-section` part | The declared expanded length, or the expanded length of a section that declares none, is over 256 MiB or over the per-expansion allowance of the decode. | `record.undecoded` |
| `neutral-section` part | The `attributes` array of `NeuPrtSld` declares more rows than its section holds bytes (§8.9). | `record.unreadable` |
| `neutral-section` part | The `NeuPrtSld` section holds no `attributes` field or holds more than one, the field holds a value form other than the object array, or a row holds a value type or class that the decoder does not read (§8.9). | `record.undecoded` |
| `pmi-attribute-row` part | A geometric-tolerance type row or a dimensional row has a null `ref_id` or `ref_type` (§8.9). | `record.undecoded` |
| `component-rows` part | A row breaks the row grammar: a fixed token or field header differs, a field runs past the section, a name is not UTF-8, a repeat token starts a run or runs past its end, or a frame slot is not finite (§9). | `record.unreadable` |
| `component-rows` part | A row holds a value form that the decoder does not read: a frame-slot token that §9.1 does not list, a `tha_ref` value other than `e1`, or an empty name or a name with a control character (§9). | `record.undecoded` |
| `component-table` part | A `members` field opens no table array that the reader reads, its section holds more than one `members` field, or another `NeuAsmSld` section also holds a component table (§9). | `record.undecoded` |
| `feature-table-rows` part | A feature table declares more rows than the reader decodes. | `record.undecoded` |
| Placed occurrence | The row frame is not a rigid placement (§9). | `record.unreadable` |
| Legacy type-1, type-2, type-5, type-6, type-7, type-9, or type-11 value row | A scalar row without continuation rows holds text that breaks the scalar grammar of its type, or an array whose element runs all read has run counts that do not sum to the product of its extents (§1). | `record.unreadable` |
| Legacy type-1, type-2, type-5, type-6, type-7, type-9, or type-11 value row | A scalar row has continuation rows, a type-2 or type-6 array header has no element rows, an element row holds text that the decoder does not read, a run-count product is larger than the decoder index width, or a real word decodes to a non-finite value (§1). A `[1]` array and its direct element rows give one entry. | `record.undecoded` |
| Legacy type-3, type-4, or type-10 scalar value row | The row uses an undefined continuation form. | `record.undecoded` |
| PMI record of geometric-tolerance or dimensional attributes | The attributes form no PMI record. | `record.undecoded` |
| Face | Face admission rejects the face, or the component admission gate withholds it. | `record.undecoded` |

Three codes carry the strict floor `warning` (CADIR §3.2). Each reports a
stated count that the input breaks and that the decoder reads past:

- `legacy.object-array-incomplete`: a type-0 array has direct element rows, and
  their count is not the product of its extents (§1).
- `legacy.string-array-incomplete`: a type-10 array without continuation rows
  has direct string rows that all read, and their count is not its first
  extent (§1).
- `assembly.member-table-incomplete`: the component table closes with a row
  count other than `count`, or the section ends inside a row that a row
  terminator announces (§9).

`assembly.member-table-unread` reports an `ASSEMBLY` header in a file that
holds neither a `members` field in a `NeuAsmSld` section nor a legacy feature
list, a legacy component feature that does not read, and a legacy component that
is not placed (§9.2). It carries no strict floor.

## 11. Drawing metadata

A drawing file has the model kind `DRAWING` in the second token of its `#UGC:1`
or `#UGC:2` header line. Because no `ProductDefinitionKind::Drawing` variant
exists in CADIR, the root product definition leaves `kind` unset for a drawing.

The decoder scans these drawing-owned sections (raw or expanded when stored as
Unix `compress` streams). Embedded internal-part sections (`*IntPrt*`) are
excluded so their records do not mix with the host drawing:

- `Dwg_Models`: reads `e0 0a model_names\0 f8 <count>` followed by
  NUL-terminated referenced model filenames.
- `Dwg_Objects`: reads `e0 00 p_objname\0 e3 [e0 01 object_type\0 <byte>]
  e0 0a name\0 <name>\0` model references and deduplicates case-insensitively
  against `Dwg_Models`.
- `Dwg_Drawing` and `DwgData`: reads `format_info` sheet records beginning with
  `e0 00 format_info\0 e3 e0 01 size_flag\0`, followed by `x_size`, `y_size`,
  optional `saved_grid_step` and `saved_unit`, optional format `name` (with
  optional `f2` framing byte), `page_number` (`f6` for `-1`, otherwise a
  compact integer), screen `height` and `width`, `draw_scale`, optional
  `attributes`, and optional `sheet_name`. It also records each `view_ptrs`
  array (`e0 00 view_ptrs\0 f8 <count>`) and reads the named first view header
  (`id`, `name`, `page_id`, `model_name`).

Physical sheet size in millimetres is `(x_size, y_size)` multiplied by the
`saved_unit` scale factor when known (`0x0b` = `1.0` mm, `0x01` = `25.4` mm/in).
When `saved_unit` is absent or unrecognized, the decoder falls back to
`(width / draw_scale, height / draw_scale)`.

Each decoded sheet projects into `ir.model.drawings` as a `Sheet` referenced by
a `DrawingSet` (`creo:drawing:set#root`). When `format_name` is present, a
`Template` carries the sheet size and name, and the `Sheet` references it.
Drawing metadata losses report:

- `drawing.content-not-transferred`: a `DRAWING` header has no readable sheet
  records or drawing sections.
- `drawing.referenced-models-external`: external models listed in `Dwg_Models`
  or `Dwg_Objects` (not opened).
- `drawing.views-not-transferred`: declared `view_ptrs` records are not
  transferred to CADIR views.
- `drawing.sheet-size-unresolved`: a sheet has neither a known `saved_unit`
  with positive dimensions nor a positive screen scale.
