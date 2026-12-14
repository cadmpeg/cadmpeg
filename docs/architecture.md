# cadmpeg architecture

cadmpeg decodes native CAD formats into `CadIr` version 11 with a companion source-fidelity sidecar, then validates, measures, diffs, or encodes the result.

- [cad-ir.md](cad-ir.md): document model overview.
- [dialects.toml](../crates/cadmpeg-registry/docs/dialects.toml): format dialect identities.
- [dialect-support.toml](../crates/cadmpeg-registry/docs/dialect-support.toml): per-dialect read/write dispositions.
- [format-support.md](format-support.md): rendered format support ladder and profiles.

## Pipeline

```text
native CAD -> detect + inspect -> container summary

native CAD or CADIR -> load + decode/parse -> CadIr
                                               |-- dump    -> .cadir.json
                                               |-- check   -> check report
                                               |-- measure -> measure report
                                               +-- convert -> check + plan + write -> output artifact
```

- **`inspect`:** detects a codec and lists container structure without geometry decoding.
- **`dump`:** decodes into canonical CADIR JSON (unchecked).
- **`check`:** loads or decodes an input and checks neutral, fidelity, native, and bounded measurement invariants ([admissibility-routes.md](admissibility-routes.md)). Exits `1` on any error finding.
- **`measure`:** loads or decodes at `geometry` depth and computes model-space or occurrence-space quantities with error bounds or unavailable reason codes ([measurement.md](measurement.md)). `diff --geometry` compares measured bodies without entity IDs.
- **`diff`:** compares tolerances, up axis, scope, neutral arenas, native namespaces, source metadata, annotations, and retained records by globally unique entity ID.
- **`convert`:** decodes at the target encoder's `Encoder::request` depth (`geometry` for STEP, IGES, Rhino; `design` otherwise; overridden by `--full-decode`, `--reject-lossy`, or `--container-only`), runs validation (the declared-quantity measurement findings only, and every measurement finding under `--geometry-findings`), plans, and writes. Validation errors in arenas covered by the plan's `ArenaCoverage` (`Complete` or `Declared`) charge `export:record.invalid`, which `--reject-errors` refuses (also refusing halted checks with `resource_limit` at stage `check`).

CADIR JSON loads through `CadIr::read`, accepting exact `ir_version` `"11"`, applying defined repairs, and reporting losses.

## Parametric compilation model

cadmpeg compiles parametric CAD design history from one native format into an editable target file in another native format through `CadIr` version 11. Five design constraints govern this pipeline.

1. **Kernel-free compiler architecture.** cadmpeg embeds no solid-modeling B-rep kernel and never automates or instruments vendor CAD applications. Decoders extract feature trees, sketches, constraints, expressions, configurations, and persistent topological references into `CadIr`. Target writers translate those construction programs into the target format's native design language. The target CAD application builds new B-rep geometry and resolves attachments when it reopens and rebuilds the file.
2. **Symbolic references and stored historical states.** Target writers map source persistent references into the target format's reference rules. When lowering needs geometric context from an intermediate step, the writer queries decoded historical states in `design.evaluations`. It does not run a B-rep kernel to recreate intermediate bodies.
3. **Behavioral preservation contract.** Matching initial static geometry is necessary, but it does not prove a parametric conversion. Converted files are verified against live edits: parameter changes, feature suppressions, pattern-count changes, and cache-free reopens. When a referenced entity vanishes, the converted file must fail on rebuild instead of attaching a downstream feature to another face or edge.
4. **Standalone runtime.** cadmpeg runs standalone with no runtime dependency on any CAD application. External target CAD engines or CLIs are used only during development and testing as verification oracles for rebuilds, edits, and cache-free reopens.
5. **Explicit dependency-aware fallback.** When a source feature or topological reference cannot lower natively into a target format, the writer must never bake the entire model silently into static geometry. Dependency-aware fallback freezes only the required boundary, such as an explicit imported B-rep step. The export report names the feature that triggered the cut and every upstream relationship that was severed.

## Source recovery

Default decoding recovers every readable region of a file. Format conformance defects in descriptive metadata (absent, reordered, or invalid author, date, or producer strings) emit diagnostics and preserve raw bytes without fabricating replacements.

Interpretation-controlling fields (framing bounds, delimiters, units, schema selectors) remain distinct from descriptive metadata:

- When a field fails interpretation, omit the smallest bounded dependent record or component and continue with independent content.
- Stop only when framing boundaries or required identities cannot be established, or when a resource limit is reached.
- Report codec-local loss codes with strict floors; keep conformance checks outside fatal admission when they do not govern parsing.

Examples: STEP reads header records by name while keeping schema admission separate; IGES resolves Global fields individually after delimiters resolve; Rhino scans tables without a comment header; FreeCAD separates producer metadata from schema selection.

## Decode session

Callers invoke the sealed `Codec` trait (`inspect`, `decode`); format crates implement `CodecBackend` (`inspect_impl`, `decode_impl`). The `Codec` wrapper enforces `DecodePolicy` limits, records the requested `DecodeDepth`, executes the backend, records delivered content classes in `CadIr.scope`, emits `decode/depth.not-delivered` when delivery is shallower than requested, and applies `DecodeOptions.strictness` (exempting `pinned` on container-only requests).

Codecs with a geometry-depth fast path skip design work below `Design`:

- **FreeCAD / Inventor:** skip design projection below `Design`.
- **Fusion (`.f3d`, `.f3z`):** skips design-intent decoding while keeping product prerequisites and reading Canvas and Decal images alone. A bodyless design that is not an assembly delivers `Design`, and so does an `.f3z` archive whose root member is one, together with every member it merges.
- **SolidWorks:** skips rollback marks, equations, design projection, and saved-state replay below `Design`, emitting active-configuration bodies only.

`cadmpeg_test_support::depth` verifies that geometry-depth cuts leave non-design arenas, units, tolerances, source identity, and validation unchanged.

`DecodeContext` (in `cadmpeg_core::decode`) tracks session budgets across input bytes, decompressed bytes, retained bytes, admitted entities, and recursion depth; `DecodeArena` stores byte buffers with stable addresses; `View` provides bounded, space-tagged slices. Session ceilings fuse and refuse the decode; local work caps skip one item and report a loss. Classify new `MAX_*` constants per [decode-resource-caps.md](decode-resource-caps.md).

## CLI stream and exit contract

- `dump` and `convert` write artifacts to stdout (unless `-o` is set) and diagnostics to stderr. Outputs write atomically via a temporary file in the destination directory, refusing to overwrite existing files or the input unless `--force` is passed.
- `--report FILE` (and `--json` on `inspect`, `check`, `diff`, `measure`, `query`) writes a versioned JSON envelope carrying `status` (`ok`, `refused`, or `failed`, which exit 0, 1, and 2), `refusal` (`{ stage, code, message, dialects?, target?, resource?, depth? }` or `null`), `error` (the message of an operational failure of `dump`, `convert`, or `edit`), `dialects` on summaries/decode reports/source metadata, and `target` on export reports.
- Resource refusals carry `code: resource_limit` and `resource: { dimension, reason, limit, used, requested, operation }` (`dimension`: `input_bytes`, `decompressed_bytes`, `retained_bytes`, `entities`, `recursion_depth`; `reason`: `budget_exceeded` or `allocation_failed`). `--max-input-bytes` overrides the input-byte ceiling of `--limits`.
- Exit status: `0` success, `1` semantic refusal or negative verdict, `2` operational error (invalid args, codec/resource failure, I/O error).

## Loss reports and strictness

Decoders return `DecodeReport` (`DecodeTransfer` tagged as `container`, `geometry`, or `design` plus `geometry_transferred`, coverage census, notes, and `LossNote` entries). Every codec defines a `*LossCode` enum in `src/loss.rs` whose `code.note(message)` pins the `family.detail` ID, `LossTaxonomy`, severity, and strict floor.

Encoders return `ExportReport` (format ID, `target`, entity census, losses, notes, and `write_path`):

- `verbatim_replay`: unchanged retained source bytes (F3D, SLDPRT, IGES, SolidCraft).
- `patched`: retained source patched in place (F3D, SLDPRT, FreeCAD, SolidCraft).
- `synthesized`: generated from neutral IR (F3D, SLDPRT, IGES, CADIR, STEP, Rhino, SolidCraft, USD, XT).

Replaying or patching retained records marked `untyped` charges `export:source.carried` (Info), plus `export:source.unchecked` (Warning) on patched writes.

`Strictness` (`cadmpeg_ir::report::strictness`) holds a severity `floor`, explicit `codes`, and `pinned` (refusing losses at or above their strict floor). `Codec::decode`, `Encoder::plan`, and `Measurer` enforce it identically, returning `strict_decode_rejected`, `strict_export_rejected`, or `strict_measure_rejected`.

## Architecture invariants

1. **One primary dialect layer.** `DialectLayers` enforces a single primary layer and unique `(format, instance)` keys at construction. Inspection charges losses directly as `LossNote`.
2. **Dialect-free persistent IDs.** Entity IDs omit dialect strings so improved classification never churns diffs or goldens.
3. **Dialect-free neutral model.** Neutral arenas carry no dialect discriminants; `CadIr.source.dialects` retains full source classification as metadata.
4. **Independent CADIR version axis.** `CadIr.ir_version` versions cadmpeg's own wire (exact-match, no migrations) separately from vendor file dialects.
5. **Unconditional retention and unified codecs.** `SourceFidelity` and the three write paths never gate on version allowlists, and one codec owns all dialects of its format.
6. **Open-world tolerance of unknown records.** Unrecognized records are retained with losses so codecs tolerate newer vendor revisions.
7. **Explicit transfer accounting.** Every drop uses a typed `*LossCode` with pinned taxonomy, severity, and strict floor (plus `TransferLedger` closure on IGES).
8. **Honest write targets.** `ExportReport.target` always names the exact dialect re-classified when the written bytes are decoded back.
9. **Orthogonal fidelity resolution.** `NotProvided`, `NotConsumed`, `Replayed`, and `Degraded` describe sidecar usage only. Dialect changes charge `target.source-dialect-displaced` or `target.request-displaced` without marking fidelity degraded.
10. **Structural refusal only.** `read = "refused"` in `dialect-support.toml` requires a typed structural `refusal` cause (alternate unparsed encoding or missing framing evidence). Unlisted version numbers decode via `Admission::Unverified` (naming the substituted grammar in `using`) or `Admission::Residual` with a dialect-unverified loss.
11. **Measurement as oracle.** Decoders and encoders never branch on `cadmpeg-measure`. Source policy permits production `cadmpeg-measure` dependencies only in `cadmpeg`, `cadmpeg-registry`, and `cadmpeg-codec-f3d` (exclusively under `crates/cadmpeg-codec-f3d/src/writer/` for body boxes).
12. **Two separate registries.** `dialects.toml` describes vendor formats; `dialect-support.toml` describes cadmpeg's implementation.
13. **Single-authored dialect constants.** `scripts/check-dialects.py --write-generated` generates private Rust dialect-ID modules from `dialects.toml`; codecs never duplicate dialect ID literals.

## Crate map

| Crate | Responsibility |
| --- | --- |
| `cadmpeg` | CLI orchestration, conversion workflow, inspection, querying, and output dispatch. |
| `cadmpeg-registry` | Codec registration, content detection, `resolve_and_inspect_with`, output catalog, compiled dialect registries, composed validation, and repro bundles. |
| `cadmpeg-ir` | `CadIr` v11 data model, validation, diff, codec/encoder traits, reports, and source-fidelity sidecars. |
| `cadmpeg-measure` | Geometric measurement oracle and ID-free geometric diffing. |
| `cadmpeg-tessellate` | Display tessellation and derived parameter-space boundary traces for B-rep faces. |
| `cadmpeg-core` | Decode budgets, arenas, views, container entries, checked conversions, text/JSON helpers, and `CodecError`. |
| `cadmpeg-derive` | `DeserializeName`, `DeserializeTagged`, and `StructuralOrd` proc-macros for wire types. |
| `cadmpeg-container` | Budgeted ZIP, CFB, and compression primitives. |
| `cadmpeg-asm` | Shared ShapeManager (ASM) and Spatial ACIS header, SAB/SAT framing, B-rep, and patch primitives. |
| `cadmpeg-parasolid` | Shared Parasolid schema tokens, dialect identity, XMT pointers, neutral-binary record and Deltas grammar, fixed-record layout, carrier and topology model, neutral IR projection, decode driver, and stream emitter. |
| `cadmpeg-protein` | Schema-driven decoder for Autodesk Protein appearance/material packages. |
| `cadmpeg-layout-tables` | Typed access to generated binary layout tables. |
| `cadmpeg-test-support` | Shared fixtures, admissibility builders, depth checks, and golden helpers. |
| `cadmpeg-codec-alibre` | Alibre Design `.AD_PRT`/`.AD_SMP` compound, ACIS body, and `STEP_DATA` history decode; `.AD_ASM` assembly expansion. |
| `cadmpeg-codec-catia` | CATIA V5 `.CATPart` `V5_CFV2` inspection and decode. |
| `cadmpeg-codec-creo` | PTC Creo `.prt` PSB inspection and decode. |
| `cadmpeg-codec-edrawings` | SolidWorks eDrawings `.eprt`/`.easm` ZIP/HSF inspection and faceted B-rep decode. |
| `cadmpeg-codec-f3d` | Autodesk Fusion `.f3d`/`.f3z` decode, parallel member composition, patching, and synthesis. |
| `cadmpeg-codec-freecad` | FreeCAD `.FCStd` decode and retained-document patching. |
| `cadmpeg-codec-iges` | IGES Fixed/Compressed ASCII and Binary decode, replay, and Fixed ASCII writing. |
| `cadmpeg-codec-inventor` | Autodesk Inventor `.ipt`/`.iam` CFB/RSe, ASM/ACIS body, assembly, and design decode. |
| `cadmpeg-codec-ironcad` | IronCAD `.ics` scene decode. |
| `cadmpeg-codec-nx` | Siemens NX `.prt` `SPLMSSTR`/CFB, Parasolid, Display JT, and object-model decode. |
| `cadmpeg-codec-onshape` | Offline Onshape bundle v1 decode. |
| `cadmpeg-codec-pvz` | PTC Creo View `.pvz` package, `.pvs` structure, and `.ol` exact/tessellated decode. |
| `cadmpeg-codec-rhino` | Rhino `.3dm` decode and versioned source-less writing (archives 50 through 80). |
| `cadmpeg-codec-sat` | Bare ASM/ACIS `.sat`/`.smt`/`.smb`/`.sab` stream decode. |
| `cadmpeg-codec-sldprt` | SolidWorks `.sldprt`/`.sldasm` decode, replay, in-place patching, and bounded synthesis. |
| `cadmpeg-codec-solidcraft` | SolidCraft `.sc`/`.solidcraft` decode, verbatim replay, parameter patching, and source-less parametric synthesis. |
| `cadmpeg-codec-solidedge` | Solid Edge `.par`/`.psm`/`.asm` compound and Parasolid decode. |
| `cadmpeg-codec-step` | STEP Part 21 (AP203/AP214/AP242) decode and semantic writing. |
| `cadmpeg-codec-usd` | OpenUSD USDA/USDC/USDZ decode, composition, physics, materials, and writing. |
| `cadmpeg-codec-xt` | Standalone Parasolid `.x_b` and `.x_t` transmit-file decode through the shared XT driver, and `.x_b` writing. |
| `cadmpeg-fuzz` | Nightly `cargo-fuzz` targets (excluded from default workspace). |

The `cadmpeg-parasolid` boundary: the crate owns the Parasolid XT stream grammar and model. It reads the schema token and the base or embedded schema field lists, the node-sequence and emitted compact record framing, the Deltas grammar, XMT identity and pointers, the carrier and topology model, and the neutral IR projection with its host policy. It also owns the XT stream emitter and the decode driver. NX, SLDPRT, and the standalone transmit file are hosts: each owns its container extraction, stream selection and merge, native object model, source attachments, loss vocabulary, and report prose.

## Codec interface

Input codecs implement `CodecBackend` (wrapped by `Codec`):

- `id() -> FormatId`: stable codec name for registry lookup and `--input-format`.
- `detect(&DecodeContext, View) -> Result<Confidence, CodecError>`: prefix-based format detection.
- `detect_whole`: whole-input fallback called when the prefix holds the entire input and prefix detection matched nothing (defaults to `detect`).
- `inspect(&mut dyn ReadSeek, &InspectOptions) -> Result<ContainerSummary, CodecError>`: container enumeration and inspection-depth losses.
- `decode(&mut dyn ReadSeek, &DecodeOptions) -> Result<DecodeResult, DecodeFailure>`: full decode returning `CadIr`, `DecodeReport`, and `SourceFidelity`.

Native writers implement `EncoderBackend` (wrapped by `Encoder`). `Codec::decode` owns strict refusal (`DecodeFailure::StrictRejected`), keeping policy refusals separate from byte-level `CodecError` failures; codecs report losses with strict floors and add no local strict gate.
