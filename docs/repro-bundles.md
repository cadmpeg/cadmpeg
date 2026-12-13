# Reproduction bundles

A reproduction bundle is a compact JSON envelope with `document` (a `CadIr` fragment with `fragment: true` matching the current `IR_VERSION`) and `metadata` (signature, root IDs, application context, arena manifest, and optional `incomplete_reason`).

## Library API

Entry points live in `cadmpeg_registry::repro`:

```rust,ignore
pub fn cut(document: &Document, finding: &Finding, options: &CutOptions)
    -> Result<Bundle, CodecError>;
pub fn check(bundle: &Bundle) -> Vec<Finding>;
pub fn shrink(bundle: &Bundle, signature: &Signature, budget: Duration,
    cancel: &dyn Fn() -> bool) -> Bundle;
```

- `Document` is `cadmpeg_ir::CadIr`; `Finding` is a validation finding.
- `CutOptions::context` accepts a caller-owned JSON object stored verbatim as `AttributeJson`.
- Defaults cap selected closures at 1,000,000 rows and 64 MiB of compact JSON (the source document may exceed these). Exceeding a bound or cutting a global-context finding returns a bounded header document with `metadata.incomplete_reason`.
- `cadmpeg_registry` composes neutral, source-fidelity, native, and measurement validation; `cadmpeg_ir` owns closure extraction and signature matching.

## CLI workflow

```sh
cadmpeg check input.cadir.json --report report.json
cadmpeg repro --from report.json --finding 0 -o bundle.json
cadmpeg check --fragment bundle.json --json
```

`check --report` records the absolute `input_path`; keep the source file intact until `repro` finishes. `repro` verifies complete cuts against their signature, writes compact JSON to a new output path, logs any `incomplete_reason` to stderr, and succeeds unless `--require-reproduction` is passed. Report and bundle inputs have a 256 MiB limit.

`--shrink` reduces the written fragment while its check still reproduces the finding signature. It stops when `--shrink-budget` seconds end. The default budget is 10 seconds. The value is a finite number of seconds greater than 0. The result is not guaranteed to be minimal. Shrinking does not make the fragment anonymous. The command prints the original and shrunk byte and record sizes, the reduction, whether the signature reproduced, and the budget. `--json` writes that summary as JSON on standard output.

```sh
cadmpeg repro --from report.json --finding 0 -o bundle.json --shrink
cadmpeg repro --from report.json --finding 0 -o bundle.json --shrink --shrink-budget 30
```

## Closure extraction

- **Topology findings:** start at the finding entity and related IDs, walking owners through coedges, loops, faces, shells, regions, and the owning body, keeping shared geometry carriers and faces of the selected shell while pruning parent child lists to retained IDs. Product occurrence trees stay outside topology cuts.
- **Native findings:** retain the addressed native stream, its companion MetaStream type table, and referenced neutral geometry while excluding unrelated assembly-member streams. Headers keep wire version, units, tolerances, and source codec ID; native type GUIDs and numeric payloads remain intact.
- **Discriminator probes:** codec-owned typed readers are capped at 100,000 probes and 512 MiB cumulative probe input; hitting a cap produces an incomplete bundle.

## Privacy projection

The privacy pass reads `cadmpeg_ir::CADIR_JSON_SCHEMA` and:

- consistently rewrites identity scopes and non-numeric keys;
- replaces free text with opaque tokens (while preserving codec-admitted discriminator strings such as custom feature kinds and parameter source kinds);
- reduces source classification to the codec ID and strips metadata and path strings;
- keeps numeric geometry intact and emits per-arena row counts, compact JSON byte sizes, and descriptions in the manifest.

## Signatures and fragment validation

A signature stores normalization version, stage, codec ID, open check name, severity, entity kind, normalized message, numeric observations, and a 16-hex-character SHA-256 prefix over `[signature_version, stage, codec, check, severity, entity_kind, message]`. Message normalization replaces IDs with `{entity}`, quoted strings/paths with `{text}`, and numbers with `{number}`. Numeric observations match within an inclusive 10% band (exact for zero) alongside hash equality.

Fragment validation emits `fragment_skipped` info findings for whole-document checks (carrier reachability, Fusion ACT root cardinality/ordinal coverage, external BREP/ASM history lookups, and refused native rows) while keeping local identity, reference, geometry, topology, and intra-stream checks active.

## Shrinking

`shrink` iteratively removes row groups and incoming dependents (keeping retained native context together), verifying signature reproduction under the service resource policy and default CLI measurement profile after each step, rebuilding the manifest on acceptance, and returning the last accepted bundle if the time budget expires or `cancel()` returns `true`.
