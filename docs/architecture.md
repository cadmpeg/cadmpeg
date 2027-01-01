# cadmpeg architecture

cadmpeg decodes native CAD formats into `CadIr` version 11 with a companion source-fidelity sidecar, then validates, measures, diffs, edits, or exports the result.

- [CADIR document model](cad-ir.md): document layers, identity, units, and JSON Schema.
- [Dialect definitions](../crates/cadmpeg-registry/docs/dialects.toml): format dialect identities.
- [Dialect support registry](../crates/cadmpeg-registry/docs/dialect-support.toml): per-dialect read and write dispositions.
- [Format support ladder](format-support.md): rendered format support ladder and profiles.

## Pipeline

```text
native CAD -> detect + inspect -> container summary

native CAD or CADIR -> load + decode/parse -> CadIr
                                               |-- dump    -> .cadir.json
                                               |-- check   -> check report
                                               |-- measure -> measure report
                                               +-- convert -> check + plan + write -> output artifact
```

| Command | Input | Output | Behavior |
| --- | --- | --- | --- |
| `inspect` | Native CAD | Container summary | Detects a codec and lists container structure without decoding geometry. |
| `dump` | Native CAD or CADIR | Canonical `.cadir.json` | Decodes into canonical CADIR JSON without running validation. |
| `check` | Native CAD or CADIR | Check report | Checks neutral, fidelity, native, and bounded measurement invariants ([admissibility routes](admissibility-routes.md)); exits `1` on any error finding. |
| `measure` | Native CAD or CADIR | Measure report | Loads or decodes at `geometry` depth and computes model-space or occurrence-space quantities with error bounds or unavailable reason codes ([measurement](measurement.md)). |
| `diff` | Two CADIR or native inputs | Diff report | Compares tolerances, up axis, scope, neutral arenas, native namespaces, source metadata, annotations, and retained records by globally unique entity ID. `diff --geometry` compares measured bodies without entity IDs. |
| `convert` | Native CAD or CADIR | Output artifact | Decodes at the target encoder's required depth, runs validation, plans the export, and writes the target format. |

The `convert` command orchestrates four steps:

1. **Depth selection:** decodes at the target encoder's `Encoder::request` depth (`geometry` for STEP, IGES, and Rhino; `design` otherwise). Passing `--full-decode`, `--reject-lossy`, or `--container-only` overrides this default.
2. **Validation:** runs neutral, fidelity, and native checks alongside declared-quantity measurement checks. Passing `--geometry-findings` adds all remaining measurement warnings (`RingOrder`, `Orientation`, and closure checks).
3. **Planning:** matches the target dialect and checks coverage against the plan's `ArenaCoverage` (`Complete` or `Declared`). Validation errors in covered arenas emit `export:record.invalid`.
4. **Refusal gates:** `--reject-errors` refuses writes when `export:record.invalid` is emitted and also refuses checks halted by `resource_limit` at stage `check`.

CADIR JSON loads through `CadIr::read`, which requires exact `ir_version` `"11"`, applies defined repairs, and reports any losses.

## Parametric compilation model

cadmpeg compiles parametric CAD design history from one native format into an editable target file in another native format through `CadIr` version 11. Five design constraints govern this pipeline.

1. **Kernel-free compiler architecture.** cadmpeg embeds no solid-modeling B-rep kernel and never automates or instruments vendor CAD applications. Decoders extract feature trees, sketches, constraints, expressions, configurations, and persistent topological references into `CadIr`. Target writers translate those construction programs into the target format's native design language. The target CAD application builds new B-rep geometry and resolves attachments when it reopens and rebuilds the file.
2. **Symbolic references and stored historical states.** Target writers map CADIR persistent references into the target format's reference rules. When lowering needs geometric context from an intermediate step, the writer queries decoded historical states in `design.evaluations` instead of running a B-rep kernel to recreate intermediate bodies.
3. **Behavioral preservation contract.** Matching initial static geometry is necessary, but it does not prove a parametric conversion. Converted files are verified against live edits: parameter changes, feature suppressions, pattern-count changes, and cache-free reopens. When a referenced entity vanishes, the converted file must fail on rebuild instead of attaching a downstream feature to another face or edge.
4. **Standalone runtime.** cadmpeg runs standalone with no runtime dependency on any CAD application. External target CAD engines or CLIs are used only during development and testing as verification oracles for rebuilds, edits, and cache-free reopens.
5. **Explicit dependency-aware fallback.** When a source feature or topological reference cannot lower natively into a target format, the writer must never bake the entire model silently into static geometry. Dependency-aware fallback freezes only the required boundary, such as an explicit imported B-rep step, and the export report identifies the feature that triggered the cut along with every upstream relationship that was severed.

### Writer boundary

Decoders own source semantics. CADIR owns portable meaning. Writers own target semantics. A decoder resolves source syntax, identifiers, and dependencies into neutral records. If a writer needs a missing fact, first project it in the decoder. Extend CADIR if no neutral representation exists. Do not add a pairwise translator to the writer.

Writers may use their own native records for replay and patching. For synthesis, lower the neutral program without branching on a foreign format. Follow [CADIR §3.4](cadir-v11.md#34-write): prefer an equivalent primitive, then an edit-equivalent construction, then the stored result at that feature, then omission. Report the prescribed losses. Ignore foreign `source_settings` without loss. For foreign `native_options` and `Native` operations, charge a loss naming the record.

For design expressions, use `Expression::for_design_writer`. Render the neutral tree or the target's own usable tokens. For opaque expressions, use the cached value and report flattening. Without a cache, follow the unstated-value rule in [CADIR §5.13](cadir-v11.md#513-expressions). Never reconstruct dependencies from foreign text.

## Source recovery

Default decoding recovers every readable region of a file. Format conformance defects in descriptive metadata (absent, reordered, or invalid author, date, or producer strings) emit diagnostics and preserve raw bytes without fabricating replacements.

Interpretation-controlling fields (framing bounds, delimiters, units, and schema selectors) are handled separately from descriptive metadata:

- When a field fails interpretation, the decoder omits the smallest bounded dependent record or component and continues with independent content.
- Decoding stops only when framing boundaries or required identities cannot be established, or when a resource limit is reached.
- Codecs report codec-local loss codes with strict floors and exclude non-parsing conformance checks from fatal admission.

For example, STEP reads header records by name while keeping schema admission separate, IGES resolves Global fields individually once delimiters resolve, Rhino scans tables without requiring a comment header, and FreeCAD separates producer metadata from schema selection.

## Decode session

Callers invoke the sealed `Codec` trait (`inspect`, `decode`), while format crates implement `CodecBackend` (`inspect_impl`, `decode_impl`). The `Codec` wrapper enforces `DecodePolicy` limits, records the requested `DecodeDepth`, executes the backend, records delivered content classes in `CadIr.scope`, emits `decode/depth.not-delivered` when delivery is shallower than requested, and applies `DecodeOptions.strictness` (exempting `pinned` on container-only requests).

Codecs with a geometry-depth fast path skip design work below `Design`:

- **FreeCAD and Inventor:** skip design projection below `Design`.
- **Fusion (`.f3d`, `.f3z`):** skips design-intent decoding while retaining product prerequisites and reading Canvas and Decal images on their own. If a design has no bodies and is not an assembly, it still delivers `Design`; an `.f3z` archive whose root member meets that condition delivers `Design` together with every member it merges.
- **SolidWorks:** skips rollback marks, equations, design projection, and saved-state replay below `Design`, emitting active-configuration bodies only.

`cadmpeg_test_support::depth` verifies that geometry-depth cuts leave non-design arenas, units, tolerances, source identity, and validation unchanged.

[`DecodeContext`](../crates/cadmpeg-core/src/decode/context.rs) tracks session budgets across input bytes, decompressed bytes, retained bytes, admitted entities, and recursion depth. `DecodeArena` stores byte buffers with stable addresses, and `View` provides bounded, space-tagged slices. Session ceilings fuse and refuse the decode, whereas local work caps skip one item and report a loss. Classify new `MAX_*` constants according to [decode-resource-caps.md](decode-resource-caps.md).

## CLI stream and exit contract

`dump`, `convert`, and `edit` write artifacts to stdout (unless `-o` is set) and diagnostics to stderr. Outputs are written atomically via a temporary file in the destination directory, refusing to overwrite existing files or the input file unless `--force` is passed.

### Exit status codes

| Code | Meaning |
| --- | --- |
| `0` | Success. |
| `1` | Semantic refusal or negative verdict (failed `check`, refused write, or differing `diff` inputs). |
| `2` | Operational error (invalid arguments, codec or resource failure, or I/O error). |

### JSON report envelope (`--report FILE` / `--json`)

`--report FILE` (and `--json` on `inspect`, `check`, `diff`, `measure`, and `query`) writes a JSON envelope containing:

| Field | Description |
| --- | --- |
| `ir_version`, `command`, `generator` | Wire version (`"11"`), invoking subcommand name, and binary identifier. |
| `status` | `"ok"`, `"refused"`, or `"failed"`, which exit `0`, `1`, and `2`. |
| `error` | The message of an operational failure of `dump`, `convert`, or `edit` that has no typed refusal. |
| `refusal` | `null` on success, or `{ stage, code, message, dialects?, target?, resource?, depth? }`. |
| `input_path` | Optional canonical input path recorded on `check --report`. |
| Command payload | Command-specific sections such as `summary`, `decode_report`, `check_report`, `export`, or `measure`. |

Resource refusals report `code: "resource_limit"` with `resource: { dimension, reason, limit, used, requested, operation }`, where `dimension` is `input_bytes`, `decompressed_bytes`, `retained_bytes`, `entities`, or `recursion_depth`, and `reason` is `budget_exceeded` or `allocation_failed`. `--max-input-bytes` overrides the input-byte ceiling of `--limits`.

```json
{
  "ir_version": "11",
  "command": "convert",
  "generator": "cadmpeg",
  "status": "failed",
  "refusal": {
    "stage": "decode",
    "code": "resource_limit",
    "message": "input_bytes limit exceeded",
    "resource": {
      "dimension": "input_bytes",
      "reason": "budget_exceeded",
      "limit": 1048576,
      "used": 0,
      "requested": 2097152,
      "operation": "read_input"
    }
  }
}
```

## Loss reports and strictness

Decoders return `DecodeReport`, which contains `DecodeTransfer` (tagged as `container`, `geometry`, or `design` plus `geometry_transferred`), a coverage census, notes, and `LossNote` entries. Every codec defines a `*LossCode` enum in `src/loss.rs` whose `code.note(message)` binds the `family.detail` ID, `LossTaxonomy`, severity, and strict floor.

Encoders return `ExportReport`, which records the format ID, `target`, entity census, losses, notes, and `write_path`. The CLI reports the path the encoder took. The format lists below describe current capabilities, not a guarantee for every input or dialect:

- `verbatim_replay`: unchanged retained source bytes (F3D, SLDPRT, IGES, SolidCraft, FreeCAD).
- `patched`: retained source patched in place (F3D, SLDPRT, FreeCAD, SolidCraft).
- `synthesized`: generated from neutral IR (F3D, SLDPRT, FreeCAD, IGES, CADIR, STEP, Rhino, SolidCraft, USD, XT).

Replaying or patching retained records marked `untyped` emits `export:source.carried` (`Info`), plus `export:source.unchecked` (`Warning`) on patched writes.

[`Strictness`](../crates/cadmpeg-ir/src/report/strictness.rs) specifies a severity `floor`, explicit `codes`, and `pinned` (refusing losses at or above their strict floor). `Codec::decode`, `Encoder::plan`, and `Measurer` enforce it identically, returning `strict_decode_rejected`, `strict_export_rejected`, or `strict_measure_rejected`.

## Architecture invariants

1. **One primary dialect layer.** `DialectLayers` enforces a single primary layer and unique `(format, instance)` keys at construction. Inspection emits losses directly as `LossNote`.
2. **Dialect-free persistent IDs.** Entity IDs omit dialect strings so improved classification never churns diffs or goldens.
3. **Dialect-free neutral model.** Neutral arenas contain no dialect discriminants; `CadIr.source.dialects` retains full source classification as metadata.
4. **Independent CADIR version axis.** `CadIr.ir_version` versions cadmpeg's own wire (exact-match, no migrations) separately from vendor file dialects.
5. **Unconditional retention and unified codecs.** `SourceFidelity` and the three write paths never gate on version allowlists, and one codec handles all dialects of its format.
6. **Open-world tolerance of unknown records.** Unrecognized records are retained with losses so codecs tolerate newer vendor revisions.
7. **Explicit transfer accounting.** Every drop uses a typed `*LossCode` with pinned taxonomy, severity, and strict floor (plus `TransferLedger` closure on IGES).
8. **Honest write targets.** `ExportReport.target` always identifies the exact dialect re-classified when the written bytes are decoded back.
9. **Orthogonal fidelity resolution.** `NotProvided`, `NotConsumed`, `Replayed`, and `Degraded` describe sidecar usage only. Dialect changes emit `target.source-dialect-displaced` or `target.request-displaced` without marking fidelity degraded.
10. **Structural refusal only.** `read = "refused"` in [`dialect-support.toml`](../crates/cadmpeg-registry/docs/dialect-support.toml) requires a typed structural `refusal` cause (alternate unparsed encoding or missing framing evidence). Unlisted version numbers decode via `Admission::Unverified` (identifying the substituted grammar in `using`) or `Admission::Residual` with a dialect-unverified loss.
11. **Measurement as oracle.** Decoders and encoders never branch on `cadmpeg-measure`. Source policy permits production `cadmpeg-measure` dependencies only in `cadmpeg`, `cadmpeg-mechanism`, `cadmpeg-registry`, and `cadmpeg-codec-f3d` (exclusively under [`crates/cadmpeg-codec-f3d/src/writer/`](../crates/cadmpeg-codec-f3d/src/writer/mod.rs) for body boxes). `cadmpeg-mechanism` measures the mass of the links that the MJCF and URDF writers write. `cadmpeg-registry` measures the shells of each solid region that states more than one, and passes the outer, void, and separate-solid roles to the STEP writer as an option.
12. **Two separate registries.** [`dialects.toml`](../crates/cadmpeg-registry/docs/dialects.toml) describes vendor formats; [`dialect-support.toml`](../crates/cadmpeg-registry/docs/dialect-support.toml) describes cadmpeg's implementation.
13. **Single-authored dialect constants.** `scripts/check-dialects.py --write-generated` generates private Rust dialect-ID modules from [`dialects.toml`](../crates/cadmpeg-registry/docs/dialects.toml); codecs never duplicate dialect ID literals.
14. **One manifest per format.** `crates/cadmpeg-codec-*/format.toml` states a format's id, name, codec type and extensions. [`scripts/format_manifests.py`](../scripts/format_manifests.py) writes the registry's descriptor rows and the format features of both Cargo manifests from it, and the CI, release and dialect scripts read it. A new format adds a manifest and runs the script; no list names every format by hand.

## Crate map

| Crate | Responsibility |
| --- | --- |
| `cadmpeg` | CLI orchestration, conversion workflow, inspection, querying, and output dispatch. |
| `cadmpeg-registry` | Codec registration, content detection, `resolve_and_inspect_with`, output catalog, compiled dialect registries, composed validation, and repro bundles. |
| `cadmpeg-ir` | `CadIr` v11 data model, diff, codec/encoder traits, reports, and source-fidelity sidecars. |
| `cadmpeg-check` | Validation of a `CadIr` document, the `ModelDraft` builders that codecs admit through, and the `Editor` session that validates each edit. It depends on no codec. |
| `cadmpeg-lower` | Lowering that every writer shares: freeze boundaries, parameter tables, edits of retained sources, and restated edge ranges, parameter-space curves, and subset curves. It depends on no codec. The sealed `Encoder` contract stays in `cadmpeg-ir`. |
| `cadmpeg-measure` | Geometric measurement oracle and ID-free geometric diffing. |
| `cadmpeg-mechanism` | The physical records that a simulation needs, derived from the parts, joints, and measured volumes of a document, and the document as the links and joints of a robot model ([`simulation.md`](simulation.md)). It depends on no codec. |
| `cadmpeg-mesh` | Triangle meshes that the mesh file codecs share: collection of the shown meshes, joining of vertices, B-rep with recognized curved faces, and design history of extrusions and cuts. |
| `cadmpeg-tessellate` | Display tessellation and derived parameter-space boundary traces for B-rep faces. |
| `cadmpeg-core` | Decode budgets, arenas, views, container entries, checked conversions, text/JSON helpers, and `CodecError`. |
| `cadmpeg-derive` | `DeserializeName`, `DeserializeTagged`, and `StructuralOrd` proc-macros for wire types. |
| `cadmpeg-container` | Budgeted ZIP, CFB, and compression primitives, and the read outcome of each CFB stream. |
| `cadmpeg-asm` | Shared ShapeManager (ASM) and Spatial ACIS header, SAB/SAT framing, B-rep, and patch primitives. |
| `cadmpeg-parasolid` | Shared Parasolid schema tokens, dialect identity, XMT pointers, neutral-binary record and Deltas grammar, fixed-record layout, carrier and topology model, neutral IR projection, decode driver, and stream emitter. |
| `cadmpeg-pdf` | Bounded PDF object, cross-reference, filter, and empty-password security handler reader, with the 3D annotations, views, and embedded files that the PRC and U3D codecs read. |
| `cadmpeg-protein` | Schema-driven decoder for Autodesk Protein appearance/material packages. |
| `cadmpeg-layout-tables` | Typed access to generated binary layout tables. |
| `cadmpeg-test-features` | Dependency features that let a per-crate test build reuse a workspace build. It has no code and is not a workspace member. |
| `cadmpeg-test-support` | Shared fixtures, admissibility builders, depth checks, and golden helpers. |
| `cadmpeg-codec-3mf` | 3MF decode and core writing. |
| `cadmpeg-codec-alibre` | Alibre Design `.AD_PRT`/`.AD_SMP` compound, ACIS body, and `STEP_DATA` history decode; `.AD_ASM` assembly expansion. |
| `cadmpeg-codec-brep` | Open CASCADE `.brep`/`.brp` decode via `cadmpeg-brep` and text V3 writing via the planner supplied from `cadmpeg-codec-freecad`. |
| `cadmpeg-codec-catia` | CATIA V5 `.CATPart` `V5_CFV2` inspection and decode. |
| `cadmpeg-codec-creo` | PTC Creo `.prt` PSB inspection and decode. |
| `cadmpeg-codec-dae` | COLLADA `.dae` decode. |
| `cadmpeg-codec-edrawings` | SolidWorks eDrawings `.eprt`/`.easm` ZIP/HSF inspection and faceted B-rep decode. |
| `cadmpeg-codec-f3d` | Autodesk Fusion `.f3d`/`.f3z` decode, parallel member composition, patching, and synthesis. |
| `cadmpeg-f3d-native` | Internal Autodesk Fusion `.f3d` native record, construction-history, identifier, byte-reading, and arena serialization types for `cadmpeg-codec-f3d`. |
| `cadmpeg-codec-freecad` | FreeCAD `.FCStd` decode, replay, retained-document patching, and schema-4 synthesis of bodies, product structure, and supported parametric histories. |
| `cadmpeg-codec-gltf` | glTF 2.0 `.gltf`/`.glb` decode. |
| `cadmpeg-codec-iges` | IGES Fixed/Compressed ASCII and Binary decode, replay, and Fixed ASCII writing. |
| `cadmpeg-codec-inventor` | Autodesk Inventor `.ipt`/`.iam` CFB/RSe, ASM/ACIS body, assembly, and design decode. |
| `cadmpeg-codec-ironcad` | IronCAD `.ics` scene decode. |
| `cadmpeg-codec-nx` | Siemens NX `.prt` `SPLMSSTR`/CFB, Parasolid, Display JT, and object-model decode. |
| `cadmpeg-codec-obj` | Wavefront OBJ decode and writing. |
| `cadmpeg-codec-off` | OFF decode and writing. |
| `cadmpeg-codec-onshape` | Offline Onshape bundle v1 decode. |
| `cadmpeg-codec-ply` | Stanford PLY decode and binary writing. |
| `cadmpeg-codec-pvz` | PTC Creo View `.pvz` package, `.pvs` structure, and `.ol` exact/tessellated decode. |
| `cadmpeg-codec-rhino` | Rhino `.3dm` decode and versioned source-less writing (archives 50 through 80). |
| `cadmpeg-codec-sat` | Bare ASM/ACIS `.sat`/`.smt`/`.smb`/`.sab` stream decode. |
| `cadmpeg-codec-sldprt` | SolidWorks `.sldprt`/`.sldasm` decode, replay, in-place patching, and bounded synthesis. |
| `cadmpeg-codec-solidcraft` | SolidCraft `.sc`/`.solidcraft` decode, verbatim replay, parameter patching, and source-less parametric synthesis. |
| `cadmpeg-codec-solidedge` | Solid Edge `.par`/`.psm`/`.asm` compound and Parasolid decode. |
| `cadmpeg-codec-step` | STEP Part 21 (AP203/AP214/AP242) decode and semantic writing. |
| `cadmpeg-codec-stl` | STL decode and writing, binary and ASCII. |
| `cadmpeg-codec-usd` | OpenUSD USDA/USDC/USDZ decode, composition, physics, materials, and writing. |
| `cadmpeg-codec-xt` | Standalone Parasolid `.x_b`/`.xmt_bin` and `.x_t`/`.xmt_txt` transmit-file decode through the shared XT driver, and `.x_b`/`.xmt_bin` writing. |
| `cadmpeg-fuzz` | Nightly `cargo-fuzz` targets (excluded from default workspace). |

### Shared Parasolid boundary

[`cadmpeg-parasolid`](../crates/cadmpeg-parasolid/src/lib.rs) implements the shared Parasolid stream grammar, topology and carrier model, neutral IR projection, XT decode driver, and stream emitter. Host codecs—Siemens NX (`cadmpeg-codec-nx`), SolidWorks (`cadmpeg-codec-sldprt`), Solid Edge (`cadmpeg-codec-solidedge`), IronCAD (`cadmpeg-codec-ironcad`), and standalone transmit files (`cadmpeg-codec-xt`)—each handle their own container extraction, stream selection and merging, native object models, source attachments, loss vocabularies, and report messages.

## Codec interface

Input codecs implement `CodecBackend` (wrapped by `Codec`):

- `id() -> FormatId`: stable codec ID for registry lookup and `--input-format`.
- `detect(&DecodeContext, View) -> Result<Confidence, CodecError>`: prefix-based format detection.
- `detect_whole`: whole-input fallback called when the prefix covers the entire input and prefix detection matched nothing (defaults to `detect`).
- `inspect(&mut dyn ReadSeek, &InspectOptions) -> Result<ContainerSummary, CodecError>`: container enumeration and inspection-depth losses.
- `decode(&mut dyn ReadSeek, &DecodeOptions) -> Result<DecodeResult, DecodeFailure>`: full decode returning `CadIr`, `DecodeReport`, and `SourceFidelity`.

Native writers implement `EncoderBackend` (wrapped by `Encoder`). `Codec::decode` enforces strict refusal (`DecodeFailure::StrictRejected`), keeping policy refusals separate from byte-level `CodecError` failures; codecs report losses with strict floors and add no local strict gate.
