# Record-layout tables

Each format has one `<format>.toml` table that defines the numeric constants from its specification: byte offsets, field widths, record sizes, and endianness. Beside it, `<format>.md` is the generated Markdown view linked from the format specification. [`crates/cadmpeg-layout-tables/tests/layout_tables/main.rs`](../../crates/cadmpeg-layout-tables/tests/layout_tables/main.rs) validates both files.

Prose byte-offset paragraphs drift against each other and against the decoders, whereas an arithmetically checked table does not. In this division of responsibility, the specification defines the semantics and the layout table defines the numbers.

## Working on a table

```sh
cargo test -p cadmpeg-layout-tables                       # validate
UPDATE_LAYOUT_DOCS=1 cargo test -p cadmpeg-layout-tables  # regenerate the .md pages
UPDATE_LAYOUT_CODE=1 cargo test -p cadmpeg-layout-tables  # regenerate crate layout.rs files
```

Never edit a `<format>.md` page or a generated `src/layout.rs` file by hand; always regenerate them from the TOML source. Editing a table without regenerating its outputs causes the test to fail. After regenerating, rebuild, run the owning crate's tests, and review the diff.

For each `byte` record, the generator emits a Rust module containing `LEN`, one offset constant per field, a `{FIELD}_VALUE` constant for each field with a `value`, and a `token` module of tag constants. Records that declare a `[[record.discrepancy]]` are omitted with an explanatory comment. Slot records, column records, composite types, widths, and endianness remain in hand-written code. `[[record.code]]` assertions are reserved for facts the emitter cannot express (such as column slices, discrepant-record arithmetic, arity tables, and scope-relative maps). Parsing functions are not generated.

Decoder code imports a record module by path or alias (`use crate::layout::block_frame_header as block;`). Never glob-import a layout module. A `byte` record can set `rust_doc_attributes = true` to emit its Rust documentation as `#[doc = "..."]` attributes instead of doc comments.

The mapping from layout tables to generated Rust files is defined by `GENERATED_LAYOUT_RS` in [`crates/cadmpeg-layout-tables/tests/layout_tables/generate.rs`](../../crates/cadmpeg-layout-tables/tests/layout_tables/generate.rs). The F3D Base Feature compact and expanded record modules also have generated files under `crates/cadmpeg-codec-f3d/src/layout/`, which the layout test regenerates and checks alongside the root file. `step` is omitted from `GENERATED_LAYOUT_RS` because STEP Part 21 has no byte-layout records.

## Validator rules

The validator enforces seven rules across every table:

- **Every record and field cites the specification.** Each entry requires a `section` and an `anchor` phrase that appears in that section, preventing invented numbers.
- **Byte records tile their declared size exactly.** Fields plus explicit `[[record.gap]]` entries must cover `[0, size)` without gaps or overlaps. Unspecified regions must be declared as gaps rather than skipped so unknowns stay visible.
- **Declared discrepancies match arithmetic checks.** The set of arithmetic errors computed by the validator must equal the set of `[[record.discrepancy]]` blocks; both undeclared overlaps and invented discrepancies fail.
- **Every multi-byte field resolves an endianness**, or sets `endianness = "unstated"` and explains in `note` that the specification omits it.
- **Code cross-checks match real parser source.** Each `[[record.code]]` asserts that a literal substring appears in the named file. The path must not contain a `tests` segment so pins track production parsers.
- **`parsed_by` points to a real parser.** Each path must exist and must not be a test file. It acts as a locator rather than a substring check.
- **Every `dialects` entry exists in the registry.** Any dialect ID listed on a record must exist in [`crates/cadmpeg-registry/docs/dialects.toml`](../../crates/cadmpeg-registry/docs/dialects.toml); removing a row from the registry fails every table that references it.

The `layout_validator_rejects_broken_tables` test runs the validator against eighteen deliberately broken fixtures in [`crates/cadmpeg-layout-tables/tests/fixtures/layout-invalid/`](../../crates/cadmpeg-layout-tables/tests/fixtures/layout-invalid/), one per rule, to verify that each check fires.

## Schema

Top-level metadata at the start of each `<format>.toml`:

```toml
schema = 1                          # schema version; only 1 exists
format = "f3d"                      # must match the file stem
spec = "docs/formats/f3d.md"        # repo-relative; anchors resolve against it
endianness = "little"               # optional file-wide default
note = "..."                        # optional scope statement
```

### `[[type]]` — composite fixed-width units

Use `[[type]]` for a fixed-width unit that the specification treats as a single field (such as a tagged chunk) so its width and endianness are defined in one place:

```toml
[[type]]
name = "sab_ref8"
bytes = 9
endianness = "little"               # required: little | big | n/a
note = "..."                        # required
section = "6.2"                     # optional; checked when present
anchor = "ref/int chunks are 9 bytes"
```

### `[[token]]` — tag inventories

Use `[[token]]` to map tag bytes to payload widths and meanings in tag-typed streams:

```toml
[[token]]
tag = "0x13"
name = "POSITION"
payload_bytes = 24                  # omit for variable-length payloads
note = "3D point, three f64"
section = "4.1"
anchor = "`0x13` | POSITION | 24 B | 3D point (3×f64)"
```

### `[[record]]` — record layouts

```toml
[[record]]
name = "body"
kind = "byte"                       # byte | slot | column
dialects = ["acis:asm-binaryfile-8"]  # optional; registry ids that read it
section = "6.2"
anchor = "**Body (61 B):**"
size = 61                           # optional; enforced for byte and column
endianness = "little"               # optional record-level default
note = "..."
parsed_by = "crates/cadmpeg-codec-rhino/src/chunks.rs"
```

`parsed_by` accepts a repository-relative parser path (such as [`crates/cadmpeg-codec-rhino/src/chunks.rs`](../../crates/cadmpeg-codec-rhino/src/chunks.rs)) or an array of paths. It locates the decoder for a stateless reader without verifying a substring.

| Record `kind` | Addressing | Validation and emitter behavior |
| --- | --- | --- |
| `byte` | 0-based byte offsets | Every field requires `offset` and a fixed width; fields and gaps must tile `[0, size)` exactly; emits Rust layout constants |
| `slot` | Ordered typed slots | Used for token streams where field position depends on preceding values; no offset arithmetic is enforced; `size` is metadata only |
| `column` | 1-based inclusive character columns | Used for fixed-column text records such as IGES cards; columns must tile `1..=size` |

`dialects` lists the [`crates/cadmpeg-registry/docs/dialects.toml`](../../crates/cadmpeg-registry/docs/dialects.toml) rows whose grammar reads the record at these offsets. It is a positive claim about those rows only: an empty list means the table has not scoped the record, never that the record is dialect-invariant. Key only on document-wide discriminants, not on version words stored inside individual records.

Avoid encoding version numbers in record names alone (`long_chunk_header_v50`), where no check prevents applying a fixed offset to the wrong version. Name the structural seam instead (such as `long_chunk_header_narrow` and `long_chunk_header_wide` for length-word width) and let `dialects` identify the versions.

### `[[record.field]]`

```toml
[[record.field]]
name = "chunk3_first_lump"
offset = 34                         # byte records
columns = "1-8"                     # column records
type = "sab_ref8"
endianness = "little"               # optional; falls back to record then file
source = "spec"                     # spec | derived | code
anchor = "`chunk[3]` @+34 = first_lump"
note = "..."                        # required when source = "derived"
value = [0x14, 0x00, 0x06, 0x00, 0x08, 0x00]
```

`value` records a constant expected by the specification—either a byte array, an ASCII string (`"V5_CFV2\u0000"`), or an integer matching the field type—and causes the emitter to generate `{FIELD}_VALUE` beside the offset constant.

`source = "derived"` denotes arithmetic over values given in the cited section (such as a stride, a preceding field's width, or a declared total). The `note` field must explain the derivation; it does not permit guessing.

Supported field types:

| Category | Types | Notes |
| --- | --- | --- |
| Integers | `u8`, `i8`, `u16`, `i16`, `u24`, `u32`, `i32`, `u64`, `i64` | Multi-byte integers require resolved endianness |
| Floats | `f32`, `f64` | Require resolved endianness |
| Single-byte flags/chars | `char`, `bool8`, `enum8` | Fixed 1-byte width |
| Fixed arrays and byte slices | `f64[3]`, `u16[5]`, `bytes[N]` | Element arrays and opaque `N`-byte spans |
| Variable-length | `cstring`, `lp_ascii`, `lp_utf16`, `token_stream`, `subrecord`, `array`, `text` | Rejected inside `byte` records; allowed in `slot` and `column` records |
| Composite | File-local `[[type]]` names | Width and endianness come from the `[[type]]` declaration |

### `[[record.gap]]`

A byte range inside a `byte` record for which the specification gives no field:

```toml
[[record.gap]]
offset = 0
size = 16
note = "Record head plus `chunk[0]`. The spec states no offset here."
```

### `[[record.discrepancy]]`

A contradiction in the specification recorded verbatim rather than resolved by guesswork:

```toml
[[record.discrepancy]]
kind = "size_mismatch"              # size_mismatch | overlap
computed = 99                       # size_mismatch: sum of declared fields
declared = 100                      # size_mismatch: size declared by spec
note = "..."                        # required; explain both readings without choosing
```

### `[[record.code]]`

A cross-check asserting that a parser agrees with the table on a fact the emitter cannot express. Do not pin a generated offset or value constant here; use `parsed_by` for parser navigation.

```toml
[[record.code]]
path = "crates/cadmpeg-codec-sldprt/src/resolved_features/selections.rs"
contains = "compact_wide_component_path(payload, marker + 18, count),"
note = "The owning component-path parser starts counted entries 18 bytes after the compact marker."
```

### `[[not_applicable]]`

Records a section of the format that has no tabulatable layout along with the reason (for example, when a section defines a text grammar rather than fixed offsets):

```toml
[[not_applicable]]
area = "Procedural intercurves and spline surfaces"
reason = "Variable-length token graphs with recursive subtypes."
section = "7.3"
anchor = "**Cache-first subtype selection**"
```
