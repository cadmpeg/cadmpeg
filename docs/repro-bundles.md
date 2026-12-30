# Reproduction bundles

A reproduction bundle is a compact JSON envelope containing `document` (a `CadIr` fragment with `fragment: true` matching the current `IR_VERSION`) and `metadata` (signature, root IDs, application context, arena manifest, and optional `incomplete_reason`).

## Library API

Entry points are defined in [`cadmpeg_registry::repro`](../crates/cadmpeg-registry/src/repro.rs):

```rust,ignore
pub fn cut(document: &Document, finding: &Finding, options: &CutOptions)
    -> Result<Bundle, CodecError>;
pub fn check(bundle: &Bundle) -> Vec<Finding>;
pub fn shrink(bundle: &Bundle, signature: &Signature, budget: Duration,
    cancel: &dyn Fn() -> bool) -> Bundle;
```

- `Document` is `cadmpeg_ir::CadIr`, and `Finding` is a validation finding.
- `CutOptions::context` accepts a caller-owned JSON object stored verbatim as `AttributeJson`.
- Default limits cap selected closures at 1,000,000 rows and 64 MiB of compact JSON, even when the source document exceeds these bounds. Exceeding a bound or cutting a global-context finding returns a bounded header document with `metadata.incomplete_reason`.
- `cadmpeg_registry` composes neutral, source-fidelity, native, and measurement validation; `cadmpeg_ir` handles closure extraction and signature matching.

## CLI workflow

```sh
cadmpeg check input.cadir.json --report report.json
cadmpeg repro --report report.json --finding 0 -o bundle.json
cadmpeg check --fragment bundle.json --json
```

`check --report` records the canonical `input_path`, so the source file must remain intact until `repro` completes. `repro` verifies complete cuts against their signature, writes compact JSON to the output path (an existing file only with `--force`), logs any `incomplete_reason` to stderr, and succeeds unless `--require-reproduction` is passed. Report and bundle inputs are capped at 256 MiB.

Passing `--shrink` reduces the written fragment while preserving signature reproduction (see [Shrinking](#shrinking)). It stops when `--shrink-budget` seconds elapse (default `10`, any finite positive number); the resulting fragment is not guaranteed to be minimal, and shrinking does not anonymize it. The command prints the original and shrunk byte and record counts, the reduction achieved, whether the signature reproduced, and the elapsed budget, or emits that summary as JSON on stdout when `--json` is passed.

```sh
cadmpeg repro --report report.json --finding 0 -o bundle.json --shrink
cadmpeg repro --report report.json --finding 0 -o bundle.json --shrink --shrink-budget 30
```

## Closure extraction

- **Topology findings:** start at the finding entity and related IDs, walking owners through coedges, loops, faces, shells, regions, and the owning body. Shared geometry carriers and faces of the selected shell are preserved, while parent child lists are pruned to retained IDs. Product occurrence trees are excluded from topology cuts.
- **Native findings:** retain the addressed native stream, its companion MetaStream type table, and referenced neutral geometry while excluding unrelated assembly-member streams. Headers preserve wire version, units, tolerances, and source codec ID; native type GUIDs and numeric fields remain intact.
- **Discriminator probes:** codec-owned typed readers are capped at 100,000 probes and 512 MiB of cumulative probe input; hitting a cap produces an incomplete bundle.

## Privacy projection

The privacy pass reads [`cadmpeg_ir::CADIR_JSON_SCHEMA`](../crates/cadmpeg-ir/schema/cadir.schema.json) and:

- consistently rewrites identity scopes and non-numeric keys;
- replaces free text with opaque tokens while preserving codec-admitted discriminator strings (such as custom feature kinds and parameter source kinds);
- replaces a native byte payload with zero bytes of the same length when it can hold text: three adjacent letters or digits, one of them a letter, in ASCII, UTF-8, an old code page, or UTF-16LE, outside a hyphenated GUID. The bytes of numbers often meet this rule too. Other byte payloads remain intact. The rule also covers a byte or code-unit payload that the record stores as an array of numbers, and the integers of a source attribute;
- writes an array of UTF-16 code units that repeats a text of its record as the code units of the opaque token;
- reduces source classification to the codec ID and strips metadata and path strings;
- preserves numeric geometry intact and emits per-arena row counts, compact JSON byte sizes, and descriptions in the manifest.

## Signatures and fragment validation

A [`Signature`](../crates/cadmpeg-ir/src/repro/signature.rs) records nine fields used to match a finding across cuts and shrinks:

| Field | Description |
| --- | --- |
| `signature_version` | Normalization contract version. |
| `stage` | Producing pipeline stage. |
| `codec` | Registry codec ID. |
| `check` | Open wire name of the check that reported the finding. |
| `severity` | Finding severity. |
| `entity_kind` | Entity kind extracted from the entity identity. |
| `message` | Normalized message (IDs replaced with `{entity}`, quoted strings/paths with `{text}`, and numbers with `{number}`). |
| `numbers` | Numeric observations, matched within an inclusive 10% band (or exact for zero). |
| `hash` | 16-character lowercase hex SHA-256 prefix computed over `[signature_version, stage, codec, check, severity, entity_kind, message]`. |

Fragment validation emits `fragment_skipped` info findings for whole-document checks (carrier reachability, Fusion ACT root cardinality/ordinal coverage, external BREP/ASM history lookups, and refused native rows) while keeping local identity, reference, geometry, topology, and intra-stream checks active.

## Shrinking

`shrink` iteratively removes row groups and incoming dependents while keeping retained native context together. After each candidate removal, it verifies signature reproduction under the service resource policy and default CLI measurement profile, rebuilding the manifest whenever a reduction is accepted. It returns the last accepted bundle if the `--shrink-budget` duration expires or `cancel()` returns `true`.
