# Source policy

Run `python3 scripts/check-source-policy.py` to check the working tree (exit `0` clean, `1` violations). Pass `--json` for structured findings and repeatable `--crate NAME` flags to filter output. Worker count defaults to available CPUs (capped by `PYTHON_CPU_COUNT`, or overridden by `CADMPEG_JOBS`).

## Structural and wire rules

- **`native_byte_array`:** serialized codec byte fields use `cadmpeg_ir::native::bytes::NativeBytes` (lowercase hex strings). Raw byte slices, fixed byte arrays, and `Vec<u8>` are rejected in serde wire declarations.
- **Bounded reads:** standard-width file reads use `View` readers; direct endian conversions require an explicit local exception (see Endian exceptions below).
- **`EvaluationFailure` propagation:** calls returning `EvaluationFailure` must preserve resource refusals via `finite_or_refusal`, `non_finite`, `?`, or a propagating `ResourceLimit` arm; error-dropping patterns and adapters fail.
- **`foreign_native_namespace`:** each codec accesses only its own native namespace.
- **Named tolerances:** literal tolerances between `1e-6` and `1e-12` use named constants or statics.
- **Bounded vector repeats:** non-literal repeat counts must use `DecodeContext::alloc_filled` after `View::counted` or `bounded_len`.
- **Unit test placement:** unit tests live with their production owner; crate-root `src/tests.rs` and test-only `#[path]` includes are rejected.
- **File size limits:** test files and inline test modules cap at 2,000 lines (excluding golden tests); production files cap at 10,000 lines (excluding `cfg(test)`); generated constant-only `layout.rs` files cap at 20,000 lines.
- **Visibility reach:** module-level `fn`, `const`, and `static` items may not declare wider visibility (such as `pub(crate)`) than their enclosing module exposes.
- **Wire mirror docs:** every field and variant of a serde conversion mirror (`try_from`, `from`, `into`, including `#[serde(flatten)]` chains) in `cadmpeg-ir`, `cadmpeg-core`, and `cadmpeg-asm` must carry a doc comment so generated JSON Schemas include property descriptions.
- **`measurement_dependency` and `measurement_use`:** production dependencies on `cadmpeg-measure` are permitted only in `cadmpeg`, `cadmpeg-registry`, and `cadmpeg-codec-f3d` (where `cadmpeg_measure` may appear only under `crates/cadmpeg-codec-f3d/src/writer/`). Other crates list it under `[dev-dependencies]` only.
- **`codec_dependency`:** no format codec lists another format codec in `[dependencies]`, `[build-dependencies]`, or a `[target.*]` dependency table. Shared behavior belongs in a shared crate. The rule follows `package` renames; `[dev-dependencies]` stay outside it.
- **Python test discovery:** `scripts/test_*.py` files may not define test classes or `test_` functions at or below `if __name__ == "__main__":`.
- **`json_second_deserializer` and `json_second_serializer`:** typed JSON reads use `serde_json::from_str` or `cadmpeg_core::serde_erase::json::{from_value, from_slice}` (`serde_json::from_value`, `from_slice`, and `Deserializer::from_slice` are rejected outside `JSON_READ_EXEMPT_FILES`). JSON writes use `cadmpeg_core::json!` and `cadmpeg_core::serde_erase::json::to_value` (`serde_json::json!` and `to_value` are rejected outside `cadmpeg-derive`).

## Numeric casts and arithmetic

- **Numeric casts:** workspace Clippy lints deny `as_conversions`, `cast_possible_truncation`, `cast_possible_wrap`, `cast_sign_loss`, `cast_precision_loss`, and `cast_lossless`. Raw casts live exclusively in `cadmpeg-core/src/convert.rs`; all other code uses those helpers, `From`, or `TryFrom`.
- **`saturating_arithmetic`:** production `saturating_*` calls are rejected. Use checked arithmetic with an explicit malformed, resource, or typed error on overflow.
- **`integer_clamp`:** integer `MAX`/`MIN` fallbacks in `unwrap_or`, `unwrap_or_else`, `map_or`, and `map_or_else` are rejected. Use `From`, `TryFrom`, or `Option`.
- **`wrapping_arithmetic` / `wrapping_exception`:** production `wrapping_*` calls require a standalone `// wrapping-exception: <reason>` comment on the immediately preceding line documenting the format's modular arithmetic. Stale or multi-call markers fail.

## Lint suppressions

`lint_suppression` rejects production `#[allow(...)]` and `#[expect(...)]` attributes. Exempt sites:

- `cfg_attr(test, ...)` and flat `all(..., test, ...)` test-only suppressions;
- the single module-level expectation in `cadmpeg-core/src/convert.rs`;
- `expect_used` and `unwrap_used` at the root of `cadmpeg-test-support`;
- one module-level `expect(dead_code)` per generated dialect-ID module.

## Portable elementary functions

Production code in `cadmpeg-ir`, `cadmpeg-tessellate`, and `cadmpeg-codec-usd` computes transcendental functions through `cadmpeg_ir::math::portable::Portable` (`platform_libm` rejects platform-libm `f64` calls such as `.sin(`, `.atan2(`, and `f64::hypot` so USD output stays byte-identical across platforms; IEEE-754 exact operations such as `.sqrt()` pass).

## Endian and discarded-value exceptions

Direct endian conversions require a standalone comment on the line immediately before one call:

```rust
// endian-exception: reconstructed-scalar
f64::from_be_bytes(reconstructed)
```

Allowed reasons are `reconstructed-scalar` and `packed-color-order`.

Production `let _ = ...` and `let _: T = ...` discards require a standalone non-empty reason comment on the immediately preceding line:

```rust
// discarded-value: the overflow test is the whole effect; ? states the refusal
let _ = self.position().checked_add(len).ok_or_else(|| error())?;
```

Stale comments (with no matching call or discard on the next line) fail. Fuzz wrappers are explicitly exempt in the checker.

## Scope and limits

Source-pattern rules scan production Rust under `crates/**/src`, excluding test/golden/integration/bench paths and `cfg(test)` blocks (comments and string literals are masked). Placement rules scan `crates/**/*.rs`; `measurement_dependency` and `codec_dependency` scan `crates/*/Cargo.toml`. Because the checker inspects syntax without type resolution, compiler lints, runtime validation, and tests remain necessary alongside it.
