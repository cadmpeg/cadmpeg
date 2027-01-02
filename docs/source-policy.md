# Source policy

Run [`scripts/check-source-policy.py`](../scripts/check-source-policy.py) to check the working tree (exit `0` clean, `1` violations). Pass `--json` for structured findings and repeatable `--crate NAME` flags to filter output. Worker count defaults to available CPUs (capped by `PYTHON_CPU_COUNT` or overridden by `CADMPEG_JOBS`).

## Structural and wire rules

| Rule ID | Topic | Requirement |
| --- | --- | --- |
| `native_byte_array` | Serialized byte fields | Codec byte fields in serde wire declarations must use `cadmpeg_ir::native::bytes::NativeBytes` (lowercase hex strings); raw byte slices, fixed byte arrays, and `Vec<u8>` are rejected. |
| `unapproved_endian_read`, `endian_exception` | Bounded reads | Standard-width file reads must use `View` readers; direct endian conversions require a standalone local exception comment (see [Endian and discarded-value exceptions](#endian-and-discarded-value-exceptions)). |
| `discarded_value` | Discarded bindings | Production `let _ = ...` and `let _: T = ...` discards require a standalone non-empty reason comment on the preceding line (see [Endian and discarded-value exceptions](#endian-and-discarded-value-exceptions)). |
| `evaluation_refusal` | `EvaluationFailure` propagation | Calls returning `EvaluationFailure` must preserve resource refusals via `finite_or_refusal`, `non_finite`, `?`, or a propagating `ResourceLimit` arm; error-dropping patterns and adapters fail. |
| `NativeToken`, `foreign_native_namespace` | Native namespaces | Each codec accesses only its own native namespace. Rust enforces this: `Native::own` and its variants take a `NativeToken`, which only the sealed `Codec` and `Encoder` wrappers mint, for the `FORMAT` of the backend they wrap. The script rejects what the token does not cover in production codec code: `namespace_any`, `namespace_any_mut`, and `iter_any`; a backend `FORMAT` that is not the codec's own; and a `#[path]` that moves `mod dialect` or `mod registry_ids` to another file. The rule prevents accidental access. It is not a security boundary. |
| `foreign_codec_semantics` | [Writer boundary](architecture.md#writer-boundary) | Writers must not interpret a foreign expression dialect, dispatch on a foreign codec-qualified name, or select behavior by foreign source format. |
| `bare_tolerance` | Named tolerances | Literal tolerances between `1e-6` and `1e-12` must use named constants or statics. |
| `unchecked_vec_repeat` | Bounded vector repeats | Non-literal repeat counts (other than existing collection lengths) must use `DecodeContext::alloc_filled` after `View::counted` or `bounded_len`. |
| `message_decision` | Words of a loss or a finding | Production code must not decide from the text of a `message` field. Decide from the code, the entity, the subjects (`LossNote::about`), or the fields of the note, or before the note is written. [Message text](#message-text) states which reads the rule reports. |
| `crate_root_tests`, `test_path_include` | Unit test placement | Unit tests belong with their production owner; crate-root `src/tests.rs` files and test-only `#[path]` attributes are rejected. |
| `test_size`, `production_size` | File size limits | Test files and inline test modules are capped at 2,000 lines (excluding golden tests); production files are capped at 10,000 lines (excluding `cfg(test)` items); generated constant-only `layout.rs` files are capped at 20,000 lines. |
| `overwide_module_visibility` | Visibility reach | Module-level `fn`, `const`, and `static` items may not declare wider visibility (such as `pub(crate)`) than their enclosing module exposes. |
| — (`--features schema` tests) | Schema descriptions | Every definition, named property, and variant in a tested JSON Schema must have a description, which the `JsonSchema` derive reads from the doc comment. The `schema_derives` and `committed_schema` tests of `cadmpeg-ir`, `cadmpeg-core`, and `cadmpeg-asm` run `cadmpeg_core::schema_docs::check_descriptions` on the committed schemas and on the root types they list. When no tested schema reaches a new wire type, add it to the `schema_derives` test of its crate. |
| `measurement_dependency`, `measurement_use` | Measurement isolation | Production dependencies on `cadmpeg-measure` are permitted only in `cadmpeg`, `cadmpeg-mechanism`, `cadmpeg-registry`, and `cadmpeg-codec-f3d` (where `cadmpeg_measure` may appear only under `crates/cadmpeg-codec-f3d/src/writer/`); other crates may list it under `[dev-dependencies]` only. |
| `module_layers` | Module layers | The top-level production modules of a crate use each other in one direction only. A reference that closes a cycle fails, and so does one against the `order` that [`module-layers.toml`](module-layers.toml) gives a crate. Its `backward` lists name the references that still point the wrong way: remove an entry with its last reference, and add none. `python3 scripts/module_layers.py CRATE` lists the references of each entry. |
| `record_literals` | Record literals | A literal of a CADIR record that derives `New` ends in `..Record::new(..)`, or is the constructor call itself. One that names every field breaks when the record gains an optional one. `python3 scripts/record_literals.py --fix PATH` rewrites it. A literal that carries each field over from the same field of one other value stays: there a new field has to break it, or its value is lost. |
| `codec_dependency` | Codec isolation | No format codec may list another format codec in `[dependencies]`, `[build-dependencies]`, or any `[target.*]` dependency table (shared behavior belongs in a shared crate). The rule follows `package` renames and excludes `[dev-dependencies]`. |
| `authoring_path` | Authoring paths | Checked-in `.rs`, `.json`, `.md`, `.toml`, `.txt`, `.py`, `.sh`, `.command`, `.log`, and `.exit` files under `crates/` and `docs/` must not contain absolute authoring-machine paths. |
| `json_second_deserializer`, `json_second_serializer` | Canonical JSON APIs | Typed JSON reads must use `serde_json::from_str` or `cadmpeg_core::serde_erase::json::{from_value, from_slice}` (`serde_json::from_value`, `from_slice`, `value::{from_value, from_slice}`, and `Deserializer::from_slice` are rejected outside `JSON_READ_EXEMPT_FILES`). JSON writes must use `cadmpeg_core::json!` (enforced by Clippy `disallowed_macros`) and `cadmpeg_core::serde_erase::json::to_value` (`serde_json::to_value`, `value::to_value`, and `value::{to_value}` are rejected outside `cadmpeg-derive`). |
| — (convention) | Python test discovery | `scripts/test_*.py` files must not define test classes or `test_` functions at or below `if __name__ == "__main__":`. |

## Numeric casts and arithmetic

| Rule ID / Enforcer | Topic | Requirement |
| --- | --- | --- |
| Workspace Clippy lints | Numeric casts | `as_conversions`, `cast_possible_truncation`, `cast_possible_wrap`, `cast_sign_loss`, `cast_precision_loss`, and `cast_lossless` are denied. Raw casts are confined to [`crates/cadmpeg-core/src/convert.rs`](../crates/cadmpeg-core/src/convert.rs); all other code uses those helpers, `From`, or `TryFrom`. |
| Workspace Clippy lints | Panics and disallowed macros | `panic`, `unreachable`, and `disallowed_macros` (`serde_json::json!`) are warned (and promoted to errors). `allow-panic-in-tests` permits `panic!` in tests; `cadmpeg-test-support` allows `clippy::panic` at its crate root. |
| `saturating_arithmetic` | Saturating calls | Production `saturating_*` calls are rejected; use checked arithmetic with an explicit malformed, resource, or typed error on overflow. |
| `integer_clamp` | Integer clamping | Integer `MAX` and `MIN` fallbacks in `unwrap_or`, `unwrap_or_else`, `map_or`, and `map_or_else` are rejected; use `From`, `TryFrom`, or `Option`. |
| `wrapping_arithmetic`, `wrapping_exception` | Modular arithmetic | Production `wrapping_*` calls require a standalone `// wrapping-exception: <reason>` comment on the immediately preceding line documenting the format's modular arithmetic. Stale or multi-call markers fail. |
| `arithmetic_boundaries` | Arithmetic boundaries | [`arithmetic-boundaries.toml`](arithmetic-boundaries.toml) lists each crate's enforced untrusted arithmetic boundary `modules` (sorted, unique `src/.../*.rs` paths) or a non-empty `exempt` reason. Every listed module must enable `clippy::arithmetic_side_effects` in production via a top-level `#![cfg_attr(not(test), deny(...))]`, `#![warn(...)]`, or `#![deny(...)]` attribute. When `require_all_crates = true`, every production workspace crate except `cadmpeg-test-support` must appear. |
| `allocation_boundaries` | Allocation boundaries | [`allocation-boundaries.toml`](allocation-boundaries.toml) lists each crate's enforced untrusted allocation boundary `modules` (sorted, unique `src/.../*.rs` paths) or a non-empty `exempt` reason. Every listed module must enable `clippy::disallowed_methods` (which enforces the allocation and `read_to_end` bans in [`clippy.toml`](../clippy.toml)) in production via a top-level `#![cfg_attr(not(test), deny(...))]`, `#![warn(...)]`, or `#![deny(...)]` attribute. When `require_all_crates = true`, every production workspace crate except `cadmpeg-test-support` must appear. |
| `indexing_boundaries` | Indexing boundaries | [`indexing-boundaries.toml`](indexing-boundaries.toml) lists each crate's enforced untrusted indexing boundary `modules` (sorted, unique `src/.../*.rs` paths) or a non-empty `exempt` reason. Every listed module must enable `clippy::indexing_slicing` in production via a top-level `#![cfg_attr(not(test), deny(...))]`, `#![warn(...)]`, or `#![deny(...)]` attribute. When `require_all_crates = true`, every production workspace crate except `cadmpeg-test-support` must appear. |
| `unchecked_integer_method` | Panicking integer methods | In modules listed by [`arithmetic-boundaries.toml`](arithmetic-boundaries.toml), production calls to `.pow(`, `.next_power_of_two(`, and `.next_multiple_of(` are rejected (use `checked_*`). Production `.div_ceil(`, `.div_euclid(`, and `.rem_euclid(` calls are rejected unless the divisor is a non-zero integer literal (positive for `.div_ceil(`, and not `-1` for `.div_euclid(` or `.rem_euclid(`), or `.div_euclid(` / `.rem_euclid(` operates on a float expression. |

## Lint suppressions

`lint_suppression` rejects production `#[allow(...)]` and `#[expect(...)]` attributes. Exempt sites:

- `cfg_attr(test, ...)` and flat `all(..., test, ...)` test-only suppressions;
- the single module-level expectation in [`crates/cadmpeg-core/src/convert.rs`](../crates/cadmpeg-core/src/convert.rs);
- the single `#[expect(clippy::disallowed_macros, reason = "...")]` on `json_value_from_erased` in [`crates/cadmpeg-core/src/serde_erase.rs`](../crates/cadmpeg-core/src/serde_erase.rs);
- `expect_used`, `unwrap_used`, and `panic` at the root of `cadmpeg-test-support`;
- one module-level `expect(dead_code)` per generated dialect-ID module.

## Portable elementary functions

Production code in `cadmpeg-ir`, `cadmpeg-tessellate`, and `cadmpeg-codec-usd` computes transcendental functions through `cadmpeg_ir::math::portable::Portable`. `platform_libm` rejects platform-libm `f64` calls such as `.sin(`, `.atan2(`, and `f64::hypot` so USD output stays byte-identical across platforms, while IEEE-754 exact operations such as `.sqrt()` pass.

## Endian and discarded-value exceptions

Direct endian conversions (`unapproved_endian_read`, `endian_exception`) require a standalone comment on the line immediately before one call:

```rust
// endian-exception: reconstructed-scalar
f64::from_be_bytes(reconstructed)
```

Allowed reasons are `reconstructed-scalar` and `packed-color-order`.

Production `let _ = ...` and `let _: T = ...` discards (`discarded_value`) require a standalone non-empty reason comment on the immediately preceding line:

```rust
// discarded-value: the overflow test is the whole effect; ? propagates the refusal
let _ = self.position().checked_add(len).ok_or_else(|| error())?;
```

Stale comments (with no matching call or discard on the next line) fail. Fuzz wrappers are explicitly exempt in the checker.

## Message text

The types do not prevent a decision from the text of a loss or a finding, because `message` is a public `String`. `message_decision` reports a read of a `message` field, of any type, in two places:

- In the condition of an `if`, a `while`, or a `match` guard, and in the arguments of `retain`, `retain_mut`, `extract_if`, `dedup_by`, `dedup_by_key`, `any`, `all`, `filter`, `find`, `position`, `rposition`, `partition`, `take_while`, `skip_while`, `is_some_and`, or `is_none_or`: each read, also as an argument of a function. The operand of an `if let` or a `while let` is not such a condition.
- Anywhere: a comparison with `==` or `!=`, a `match` or `matches!` on the text, and a call on the text of `contains`, `starts_with`, `ends_with`, `strip_prefix`, `strip_suffix`, `split` and its variants, `find`, `rfind`, `matches`, `rmatches`, `match_indices`, `rmatch_indices`, `parse`, `eq`, `ne`, or `eq_ignore_ascii_case`. The text can go through an index, `as_str`, `as_ref`, `as_bytes`, `clone`, `to_owned`, `to_string`, `trim`, `trim_start`, `trim_end`, a change of case, `lines`, or `chars` first.

These reads pass in both places:

- The size or the presence of the text: `len`, `count`, `is_empty`, `is_some`, and `is_none`.
- An assignment to the field with `=` or `+=`, which is a write. A read in the assigned value or around the assignment counts.
- A type that reads its own `self.message`.

Each other read passes, such as printing and sort order. The rule therefore does not see these decisions:

- a text that a `let`, a pattern, or a `map` carries away from the field;
- a function on the text outside a condition or a predicate, such as `let hit = names(&loss.message)`, `if let Some(id) = id_in(&loss.message)`, or the closure of a `filter_map`;
- an `if let` that compares the text with a constant pattern;
- outside a condition or a predicate, a comparison or a `match` of a tuple or a `Some` that holds the text, such as `(&a.code, &a.message) == (&b.code, &b.message)`;
- a text in a field with another name, such as `reason`, or the text of an error, such as `error.to_string()`.

The rule cannot tell a decision about the layout of the text, or a rewrite of it, from a decision about the model, and it does not know the type of the field. State the reason in a standalone comment of one line, directly above the line that holds the `message` field:

```rust
match width {
    // message-text: a narrow terminal shows the first line only
    Width::Narrow => print(loss.message.split('\n').next()),
    Width::Full => print(&loss.message),
}
```

The comment admits the reads on the next line and no others. In a `match` it stands before the arm, not before the `match`. In a literal it stands before the field, and in an expression of more than one line it stands before the line with `.message`. Each further line with a reported read needs its own comment. A reason with no reported read on the next line fails. The rule skips the crate `cadmpeg-test-support`, whose helpers assert on messages for tests.

## Scope and limits

Source-pattern rules scan production Rust under `crates/**/src`, excluding test, golden, integration, and bench paths as well as `cfg(test)` blocks. The scanner masks comments and literals and checks literal values only at selected sites. Placement rules scan `crates/**/*.rs`; `measurement_dependency` and `codec_dependency` scan `crates/*/Cargo.toml`.

`foreign_codec_semantics` checks codec `src/writer.rs` and `src/writer/` against the dialect registry owners. Outside the Fusion writer, for example, it rejects `ExpressionDialect::Fusion`, comparisons and patterns such as `"f3d:Canvas" =>`, and `source.format == codec_id!("f3d")`. Same-format replay and patching, generic metadata handling, and diagnostics are permitted. Move source interpretation to the decoder and lower neutral CADIR in the writer.

The checker inspects syntax without type resolution. It does not trace aliases or computed strings. Compiler lints, runtime validation, and tests remain necessary.
