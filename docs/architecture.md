# cadmpeg architecture

cadmpeg routes native CAD through format codecs into `CadIr` version 11. Source fidelity rides beside the product document as a sidecar. Codecs may validate and encode afterward. [cad-ir.md](cad-ir.md) defines the IR. Crate docs and `cadmpeg --help` define APIs and CLI options. [dialects.toml](../crates/cadmpeg-registry/docs/dialects.toml) owns dialect identity, [dialect-support.toml](../crates/cadmpeg-registry/docs/dialect-support.toml) owns per-dialect capability, and [format-support.md](format-support.md) renders aggregate format capability.

## Pipeline

```text
native CAD ── detect + inspect ──> container summary

native CAD or CADIR ── load + decode/parse ──> CadIr
                                                ├── dump ──> .cadir.json
                                                ├── check ──> check report
                                                ├── measure ──> measure report
                                                └── convert ── check + plan + write ──> output artifact
```

- `convert` loads or decodes, checks, plans, then writes another format. It writes when the check finds errors and reports them. Each error finding in what the planned payload writes is charged to the export report as `export:record.invalid`; `--reject-errors` adds that code to the write's `Strictness`, so such a finding refuses the write. The plan's `ArenaCoverage` decides this: `Complete` writes every arena and native namespace; `Declared` writes the model arenas marked `Written` or `Reported` and the native namespace of the output format only. A finding is in the payload when its entity or an identity in its message is in it, when it names no entity, or when its entity is not in the document. A planning failure is its own refusal. A check that a resource ceiling stops before its end is reported and does not stop the write; under `--reject-errors` it refuses with `resource_limit` at stage `check`. The report keeps every finding. `check` still exits 1 on every error.
- `inspect` detects a codec and reports container structure without decoding geometry.
- `diff` reads or decodes two inputs and compares tolerances, up axis, scope, the neutral arenas, native namespaces, source metadata, source annotations, and retained records. ID-bearing records match by globally unique IDs. Vector position is not entity identity.
- `check` reads or decodes an input and checks IR invariants. Decoder and export admission subsets are in [admissibility-routes.md](admissibility-routes.md).
- `dump` runs the selected codec and serializes `CadIr` as CADIR JSON.
- `measure` reads or decodes an input at `geometry` depth and measures its bodies, faces, and edges in model space: carrier parameters, areas, lengths, boxes, volumes, and orientation readings. Each value is measured within its reported error or unavailable with a pinned reason. [measurement.md](measurement.md) states the contract. `diff --geometry` measures both inputs and compares their bodies without entity IDs.

CADIR input is read through `CadIr::read`, which accepts exactly IR version 11, repairs what it can, and reports each repair and loss. Source annotations and retained records stay in the source-fidelity sidecar. Geometry output can be written when decode transferred no geometry.

`convert` decodes native input at the depth the selected encoder plans from, `Encoder::request`: `geometry` for STEP, IGES, and Rhino, and `design` otherwise. `--full-decode` decodes at `design` whatever the output needs, and so does every `--reject-lossy` scope, since a geometry decode reports no loss for the design records it skips. `--container-only` decodes at `container` for every command and conflicts with `--full-decode`; `convert` then writes what the container-depth document holds to any output, and the export report notes the depth the writer plans from. `dump`, `check`, and `diff` decode at `design`; `measure` decodes at `geometry`; a document whose scope holds no model class measures no body and charges `measure:output.empty`, which `measure --reject-empty` refuses. The decode report line on stderr prints the depth the codec delivered.

A successful dump is not a checked model.

## Source recovery

Default decoding attempts every readable part of the source. A format's
conformance requirement is not, by itself, a reason to refuse the document.
Absent, reordered, or invalid descriptive metadata produces a diagnostic.
Retain nonconforming source content through the existing fidelity path. Do not
invent a replacement author, date, or producer version.

Distinguish descriptive metadata from fields used to interpret bytes or model
values. A recovery must state which grammar, unit, or value it uses. If a field
cannot be interpreted, omit the smallest dependent record or component whose
boundary is known and continue with independent content. Stop when the parser
cannot establish boundaries or identities needed for further decoding, or a
resource limit is reached. Do not convert every parse error into a warning.

Use codec-local diagnostics and loss codes. Keep conformance checks that provide
useful diagnostics, but run them outside the fatal admission path when they do
not control interpretation. No per-format strictness feature is needed. Existing
explicit loss policies remain separate from default recovery.

Header recovery uses this distinction in STEP, IGES, Rhino, and FreeCAD. STEP
reads header records by name and retains nonconforming metadata; its schema
admission remains separate. IGES resolves Global fields individually after it
has read the delimiters. Rhino can start its table scan without a comment.
FreeCAD producer-version metadata does not select the persistence schema.

## Decode session

The safe consumer trait is `Codec` (`inspect` / `decode`). Format crates implement the raw hook trait `CodecBackend` (`inspect_impl` / `decode_impl`). The `Codec` blanket wrapper acquires the root input under `DecodePolicy` limits, records the requested `DecodeDepth` on the `DecodeContext`, runs the backend, and finalizes a `DecodeContext`. The backend's `DecodeTransfer` reports the depth it delivered; a codec without a cheaper path delivers `Design`. FreeCAD and F3D have a geometry-depth cut: below `Design`, FreeCAD skips design projection; F3D skips design-intent decoding but keeps the product-prerequisite records, and its native validation skips the checks that resolve those records against design-intent records; it delivers `Design` for an F3Z archive, a Canvas or Decal image, or a bodyless document without a body source. Inventor, like FreeCAD, skips design projection below `Design`: a geometry request delivers `Geometry` with the native record arenas and no features, sketches, or parameters. SolidWorks skips rollback marks, equation managers, design projection, and saved-state replay below `Design`: a geometry request delivers `Geometry` with the part root and its current bodies, and removes the geometry that only inactive configurations own. `cadmpeg_test_support::depth` holds the harness every codec's golden tests run: a cut must leave every non-design model arena, units, tolerances, source identity, and validation unchanged. The wrapper records the delivered content classes in `CadIr.scope` and adds an error loss `decode/depth.not-delivered` when the delivered depth is shallower than the request. That code has no strict floor, so a `pinned` decode admits a shallower delivery. It applies the caller's `DecodeOptions.strictness` to the completed report; `pinned` is exempt for a container-only request, whose losses are by request.

`DecodeContext` holds budget counters and the address-space registry. `DecodeArena` holds byte buffers with stable addresses. A `Copy` `View` carries bounded, space-tagged navigation. `DecodeOptions` carries a `policy` field. Ownership lives in `cadmpeg_core::decode`. Classify a named `MAX_*` cap with [decode-resource-caps.md](decode-resource-caps.md) before adding a bound or a `ResourceLimits` field.

Semantic decode is bounded by the caller's `DecodePolicy`. The session counts input bytes, decompressed bytes, retained bytes, admitted entities, and recursive depth. Retained bytes are counted where decoded output keeps bytes: native record text, arena buffers, and copies of source bytes. A session ceiling refuses: the decode returns a structured resource refusal and no partial semantic document. A file-declared count is validated against the bytes that carry it before it sizes an allocation. A search, iteration, or geometric recovery runs under its own local work bound; when the bound is reached the decoder skips that item and reports the loss, and the session continues. The policy is implementation admission control; no source field changes it.

## CLI stream and exit contract

`dump` and `convert` reserve stdout for the output artifact. Diagnostics use stderr. `--report <path>` writes a machine-readable command report. The report carries the four-state dialect admission wire and always emits the dialect fields: `dialects` on every container summary, decode report, and source metadata block, and `target` on every export report. Each source layer owns its declarations inside its `DialectMatch`; source metadata has no second declaration field. The report carries top-level `status` (`ok` | `refused`) and `refusal` (`{ stage, code, message, dialects?, target?, resource?, depth? }` or null), including semantic refusal paths. `dialects` carries every identified layer on an unsupported-source refusal. `target` carries the typed request state and complete encoder catalog on an unsupported-target refusal. An `insufficient_depth` refusal carries `depth: { needed, recorded }`, the consumer's need and the document's recorded depth. A codec decode failure is a `decode`-stage `decode_failed` refusal. A resource refusal uses `code: resource_limit` and carries `resource: { dimension, reason, limit, used, requested, operation }`. `dimension` is `input_bytes`, `decompressed_bytes`, `retained_bytes`, `entities`, or `recursion_depth`. `reason` is `budget_exceeded` or `allocation_failed`. The integer fields retain the limit in force, the usage recorded by the failed operation, and the additional amount requested. `operation` is the label of that operation and also appears in the diagnostic on stderr. `stage` identifies the decode, check, plan, export, or measure stage that requested the resource. An I/O failure remains an operational exit. `inspect`, `check`, and `diff` write the same report envelope to stdout with `--json` and to the requested `--report` file, including refusal paths. A binary-stdout refusal also writes an explicitly requested report. `query --json` writes that envelope to stdout with `command` `query`, the view name in `view`, and the view result in `payload`. A `command` value is the bare top-level command word; a subcommand identity is a payload field.

Status 0 is success. Status 1 is a semantic refusal, including strict decode policy. Status 2 is an operational failure. A strict refusal from `dump` or `convert` uses `refusal.code: strict_decode_rejected` and serializes its completed decode report. Codec and resource failures use status 2 and preserve their refusal evidence in the requested report. `--max-input-bytes` overrides the input-byte ceiling of the selected `--limits` profile for decode and container inspection.

Writers create a unique temporary file in the destination directory, then rename it into place. `--force` replaces an existing file. The CLI rejects an output path that resolves to the input.

## Loss reports

Source decoders return `DecodeReport`, including a typed `DecodeTransfer`, a decode-coverage census, notes, and attributable `LossNote` entries. A `LossNote` carries its kind, severity, and message; its optional provenance names the source offset and record type, and its optional `count` is the number of source instances the note reports together. The STEP decoder reports each named opaque entity type in one `decode.opaque-record-preserved` note whose provenance tag is the entity type, whose offset is its first instance, and whose `count` is its instances. `DecodeTransfer` distinguishes container-only, geometry, and design decodes, and records the geometry outcome for geometry and design decodes. The JSON form tags the state as `container`, `geometry`, or `design`, the `DecodeDepth` it delivered, and carries `geometry_transferred` only for the last two. Validation propagates supplied decode losses unchanged.

Each codec owns a `*LossCode` enum in `src/loss.rs`. Every reported drop goes through `code.note(message)`, which pins the namespaced local code, `LossTaxonomy`, severity, and strict floor. Shared taxonomy is the category used for subsystem reporting; the stable machine-readable identifier is the codec-local `family.detail` string.

Every encoder returns an `ExportReport` with its format id, entity census, loss notes, informational notes, and a `write_path`. STEP reports reductions and omitted IR data. CADIR export reports records it cannot write and those the read gave up. IGES, F3D, and SLDPRT select among preservation and semantic generation according to their own delivery laws. FreeCAD patches a retained document. Rhino and STEP synthesize from neutral IR. Unsupported delivery is refused atomically. Decode losses remain in the command report when convert started from native CAD.

`write_path` names which of an encoder's write paths produced the bytes: `verbatim_replay` copies retained source bytes out unchanged, `patched` runs the writer over retained source content, and `synthesized` runs the writer over neutral IR content alone. The encoder sets it at the branch it takes. The distinction is not recoverable from the output, because a patch that changes nothing observable reproduces its input byte for byte. F3D and SLDPRT take all three paths. IGES takes `verbatim_replay` and `synthesized`. FreeCAD is always `patched`. CADIR, STEP, and Rhino are always `synthesized`.

Each encoder declares the decode depth it plans from as `EncoderBackend::REQUEST`, a `DecodeDepth` and a hint for the caller. STEP, IGES, and Rhino request `Geometry`: none reads a design arena. F3D, SLDPRT, FreeCAD, USD and CADIR request `Design`. `Encoder::request` exposes the declaration. `Encoder::plan` never refuses on scope: a document recording less than the request is planned from what it holds, and the report carries a note naming both depths. A writer that reuses source bytes (F3D, SLDPRT, IGES, FreeCAD) replays or patches a retained record marked `untyped` as any other, and charges `export:source.carried` (Info) on the file, with `export:source.unchecked` (Warning) beside it where the file is patched. A geometry-depth document has empty design arenas, so a geometry encoder reports no omission or refusal for them: leaving design intent out at that depth is the caller's declared choice, not an export loss.

Caller refusal is a `Strictness` value (`cadmpeg_ir::report::strictness`): a severity `floor`, a set of `codes`, and `pinned`, which refuses an entry that reaches its strict floor. The conversion layer builds one for the decode and one for the write from its flags. `--reject-lossy[=decode|export|any]` sets `floor` from `--reject-lossy-floor` (default `info`), `--reject-errors` adds `export:record.invalid`, `--reject-empty` adds `export:output.empty`, and `--no-salvage` sets the decode's `pinned`. The library applies each value, and the CLI only sets the fields. The `Codec::decode` wrapper applies `DecodeOptions.strictness` to this invocation's decode report; a restored sidecar's report does not decide. The `Encoder::plan` wrapper charges `export:record.invalid` for each carried error of `EncodeInput.validation`, applies `EncodeInput.strictness` to the completed `ExportReport`, and returns `EncodeError::StrictRejected` before any byte is written. `MeasureOptions.strictness` gates the measurement report the same way. `Strictness::default()` refuses nothing. The refusals are `strict_decode_rejected` at stage `decode` and `strict_export_rejected` at stage `export`, distinct from a planning failure. The STEP writer always emits the representable subset and records reductions in its report; the write's strictness is the owner of refusal for those losses. Other writers can reject unsupported input during planning. A format specification's "strict export rejects" sentence names the owning writer policy where one exists and the conversion stop otherwise.

## Invariants

These hold across every codec, every dialect, and every release. A change that breaks one is a change to the architecture, not to a codec.

**Every classified report has one primary layer.** `ContainerSummary` and `DecodeReport` store classified dialects as `DialectLayers`, whose constructor requires one primary layer. Layers are unique by `(format, instance)`. `None` means the report is unclassified. The invariant is enforced at construction; report consumers read the primary through `DialectLayers::primary` and do not search a flat list or panic to repair an invalid shape. Both report types carry typed `LossNote` values. Inspection charges every loss it resolves directly instead of encoding loss facts as informational strings.

**Per-entity persistent identity.** Every entity carries a globally unique id under the entity-ID grammar, and that id is what `diff`, `query graph`, `query join`, and golden stability are built on. A dialect never appears in an id: classification refines, and an id that moved when the classifier improved would churn every diff and every golden against no collision that has ever been constructed.

**The neutral model is dialect-free.** The neutral arenas and model records hold no dialect discriminant and do not branch on one. `CadIr.source` carries `SourceMeta.dialects`, the complete source `DialectLayers`, so primary and nested or carried classification survive a CADIR intermediate. This is source metadata, not neutral-model semantics. Same-format target inheritance reads only the primary match. Container, decode, and export reports carry the corresponding source layers or output target. `cadmpeg-core` carries the dialect types and no format-version branches.

**cadmpeg's own version axis is separate.** `CadIr.ir_version` describes cadmpeg. It is the single version stamp: the CADIR document, the decode sidecar, and the CLI report are exact-match on it and carry no migrations. A sidecar whose digest matches the exact CADIR bytes describes those bytes. A source dialect describes a file someone else wrote. Different lifecycles, different owners, different failure modes; they never share a type and no operation compares one to the other.

**Retention and the three write paths are unconditional.** `SourceFidelity`, retained records, and the `verbatim_replay` / `patched` / `synthesized` distinction are how cadmpeg writes back what it does not understand. Retention is never gated on a version check, and no codec is split per dialect: one codec owns its dialect set and branches inside itself. Splitting either way removes the cross-version upgrade path.

**Decoders tolerate unknown records generationally.** A record a decoder does not recognize is retained, not fatal, and not a reason to select a different decoder. This is the open-world read architecture — the same rule sfnt and protobuf converged on. Version-selected decoder variants are not a cleanup of it; they are its replacement, and they break the previous invariant.

**Transfer accounting is explicit.** Every drop goes through a `*LossCode` with a pinned `family.detail` string, a `LossTaxonomy`, a severity, and a strict floor. IGES also fills `TransferLedger` so its read, write, and loss dispositions can be checked for closure. Other codecs currently leave that ledger empty. The dialect id in a report joins a claim to one file's classification.

**Write reports are honest about bytes.** `ExportReport.target` names the dialect actually produced, on every write path, including the inherited dialect under preservation. The claim is verified against the output: re-decoding the written bytes through the codec's own classifier lands on exactly the dialect the report named. A report that names a target the bytes do not classify as is a defect, not a rounding.

**Fidelity resolution describes sidecar consumption only.** `NotProvided` means no source-fidelity sidecar was offered, `NotConsumed` means the writer did not consume an offered sidecar, `Replayed` means preserved source content was consumed, and `Degraded` means offered fidelity was eligible but could not be consumed. The sealed encoder charges `target.source-dialect-displaced` in the writer's namespace when the written row differs from the recorded same-format source dialect, when that source records no dialect, or when an `Inherit` request's source is of another format or absent (a request that names no target takes the catalog default there without a loss), and `target.request-displaced` when the written row differs from the row an explicit request names. Dialect displacement does not make fidelity degraded.

**Refusal is structural, never a version allowlist.** A genuinely undecodable variant is refused. A decodable document is never refused because its version is not on a list: the residual `unknown` row parses through its selected recovery route and charges the dialect-unverified loss. `Admission::Unverified.using` names the declared grammar that was substituted. `Admission::Residual` marks a direct residual route with no declared grammar. Strict mode plus that loss is the only refusal-policy axis; a second one would drift against the first. Enforcement: every `read = "refused"` row in `crates/cadmpeg-registry/docs/dialect-support.toml` carries a typed `refusal` cause. The closed vocabulary admits only a recognized alternate encoding with no parser grammar or evidence that selects no framing grammar. A discriminant value alone ("save format not in the band", "archive word outside the declared set") is never a reason; a row that offers one is a defect in the codec, not a fact about the format, and the fix is the selected `Unverified` or `Residual` recovery with the charged loss. Symmetry with an existing gate is not a structural reason either — an unjustified refusal is not made sound by building a second one to match it.

**Measurement is an oracle.** `cadmpeg-measure` reads decoded output and reports measured values; it never feeds a decision back into a decoder or encoder. No decoder or encoder selects a layout, carrier, sense, unit, or interpretation by measuring geometry. Outside tests, the CLI and the registry depend on the crate. The source-policy manifest rule `measurement_dependency` admits a production dependency in those two crates and in the Fusion codec, so that the Fusion writer can write measured body boxes, and fails it in any other crate. The source rule `measurement_use` fails the name `cadmpeg_measure` in production code of a codec crate outside `crates/cadmpeg-codec-f3d/src/writer/`. It matches the name; it does not follow a re-export, a wrapper or an included file out of the writer.

**The registries are two files and never one.** `crates/cadmpeg-registry/docs/dialects.toml` states which dialects exist. It describes formats, so it changes when a vendor ships. `crates/cadmpeg-registry/docs/dialect-support.toml` states what cadmpeg does with each. It describes cadmpeg, so it changes per commit. Merging them makes cadmpeg's coverage look like a property of the format, which is the claim that must never become writable.

**Dialect identity has one author.** `crates/cadmpeg-registry/docs/dialects.toml` is the source of every codec dialect-id constant. `scripts/check-dialects.py --write-generated` projects each format into its owning private Rust module; the default check compares those modules byte for byte with the registry-derived output. Codec-local enums map parser facts to those constants. They do not repeat id strings. The generated modules contain constants only, not a runtime table or a shared dialect enum.

## Crate map

| Crate                    | Responsibility                                                                                                                         |
| ------------------------ | -------------------------------------------------------------------------------------------------------------------------------------- |
| `cadmpeg`                | CLI orchestration, conversion workflow, native validators, and output dispatch.                                                        |
| `cadmpeg-registry`       | Codec registration, prefix detection, `resolve_and_inspect_with`, the output-format vocabulary, and the embedded dialect registries.                   |
| `cadmpeg-ir`             | `CadIr` version 11, validation, diff, codec traits, reports, and source-fidelity sidecars.                                              |
| `cadmpeg-measure`        | Geometric measurement of decoded models and ID-free comparison of measured bodies; an oracle; the Fusion writer may read body boxes.   |
| `cadmpeg-tessellate`     | Display meshes and parameter-space boundary traces of B-rep faces, for writers that need a proxy mesh or a pcurve.                     |
| `cadmpeg-core`           | Shared decode budgets, arenas, views, container entries, checked text, serialization helpers, and I/O helpers.                      |
| `cadmpeg-derive`         | The `DeserializeName` derive, which reads a data-free wire enum from its variant's name alone, and the `DeserializeTagged` derive, which reads a tagged wire enum's payload from JSON text. |
| `cadmpeg-container`      | Shared archive and compression helpers for container codecs.                                                                           |
| `cadmpeg-asm`            | Shared ASM and ACIS header and SAB record framing. |
| `cadmpeg-layout-tables`  | Typed access to generated format layout tables. |
| `cadmpeg-test-support`   | Shared fixtures and golden-test helpers. |
| `cadmpeg-parasolid`      | Shared Parasolid schema-token grammar, embedded-layer identity, native pointers, schema field lists, and node-sequence and Deltas reading. |
| `cadmpeg-protein`        | Shared schema and paged instance-property decoding for Protein asset packages.                                                         |
| `cadmpeg-codec-freecad`  | FreeCAD `.FCStd` inspection, decode, retained-document patching, and repacking.                                                         |
| `cadmpeg-codec-f3d`      | Fusion `.f3d` inspection, ASM/SAB geometry, design records, retained replay, selected native edits, and semantic generation.           |
| `cadmpeg-codec-inventor` | Inventor `.ipt`/`.iam` compound, RSe, part geometry, external occurrences, properties, appearances, and design-record decode.          |
| `cadmpeg-codec-sldprt`   | SolidWorks `.sldprt` container, Parasolid B-rep, features, retained replay, retained-record patching, and semantic generation.          |
| `cadmpeg-codec-rhino`    | Rhino `.3dm` inspection, decode, and semantic writing.                                                                                  |
| `cadmpeg-codec-catia`    | CATIA V5 `.CATPart` layout inspection, carrier decode, and neutral projection.                                                         |
| `cadmpeg-codec-nx`       | NX `.prt` `SPLMSSTR` extraction, Parasolid carriers, and neutral projection.                                                           |
| `cadmpeg-codec-creo`     | Creo `.prt` section decode, placed geometry, and neutral projection.                                                                   |
| `cadmpeg-codec-sat`      | Bare ASM/ACIS `.sat`/`.smt`/`.smb`/`.sab` stream inspection and B-rep transfer outside any container.                                  |
| `cadmpeg-codec-pvz`      | Creo View `.pvz` package inspection, product structure, exact B-rep, tessellation, and appearance decode.                              |
| `cadmpeg-codec-iges`     | IGES Fixed ASCII, Compressed ASCII, and Binary decode; retained replay; and bounded Fixed ASCII semantic writing.                       |
| `cadmpeg-codec-usd`      | `OpenUSD` USDA and USDC layer parsing, layer-stack composition, mesh, curve, and NURBS patch decode, and USDA, USDC, and USDZ semantic writing.               |
| `cadmpeg-codec-edrawings` | SolidWorks eDrawings `.eprt`/`.easm` package inspection, HOOPS model stream decode, faceted B-rep from display meshes, product structure, and display states.                  |
| `cadmpeg-codec-alibre`   | Alibre Design `.AD_PRT` and `.AD_ASM` compound-file inspection, ACIS body decode, and assembly expansion.                              |
| `cadmpeg-codec-onshape`  | Onshape document decode. |
| `cadmpeg-codec-solidedge` | Solid Edge document decode. |
| `cadmpeg-codec-ironcad` | IronCAD scene decode. |
| `cadmpeg-codec-step`     | STEP Part 21 inspection, decode, semantic writing, and export loss accounting.                                                         |
| `cadmpeg-fuzz`           | Nightly `cargo-fuzz` targets outside the default workspace.                                                                            |

## Codec interface

Each input codec implements `Codec`:

- `id() -> FormatId` names the codec for registry lookup and `--input-format`.
- `detect(&DecodeContext, View) -> Result<Confidence, CodecError>` identifies a format from a byte prefix.
- `detect_whole` judges a source that the registry proved the prefix holds completely. The registry calls it for every codec when the prefix is the whole source and no codec recognized the prefix. Its default is `detect`.
- `inspect(&mut dyn ReadSeek, &InspectOptions) -> Result<ContainerSummary, CodecError>` enumerates container structure and reports the losses resolved at inspection depth.
- `decode(&mut dyn ReadSeek, &DecodeOptions) -> Result<DecodeResult, DecodeFailure>` produces `CadIr`, `DecodeReport`, and source fidelity. `DecodeFailure::Codec` carries backend and resource failures.

`--input-format` selects a codec. Without it, the CLI detects one. Native writers use the separate `Encoder` trait. The Rust trait definitions are authoritative for exact signatures.

Strict decode refuses at the `Codec::decode` wrapper, which returns `DecodeFailure::StrictRejected` for the first reported loss that `DecodeOptions.strictness` refuses. `pinned` refuses a loss whose severity reaches its code's strict floor, at geometry and design depth; a container-only request keeps its losses. The refusal carries the loss code, loss message, and completed `DecodeReport`. It is not a `CodecError`: a strict refusal reports a policy decision after decode, not a defect in the bytes. A codec reports its losses with their strict floors and adds no strict gate of its own. A local gate widens the refusal predicate and reclassifies the refusal where the caller cannot see it.
