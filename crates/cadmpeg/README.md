# cadmpeg

Command-line tool for inspecting native CAD containers, dumping models to CADIR JSON, validating and measuring geometry, comparing models, converting across formats, and editing parameters and configurations.

Supported export formats include CADIR JSON, STEP Part 21 (AP203, AP214, AP242), IGES Fixed ASCII (4.0 through 5.3), OpenUSD (USDA, USDC, USDZ), Parasolid binary transmit (`.x_b`/`.xmt_bin`), and supported native subsets of `.FCStd`, `.f3d`, `.sldprt`/`.sldasm`, `.3dm`, and `.solidcraft`/`.sc`.

Each codec transfers a specific subset of geometry, topology, design intent, presentation, and metadata. Consult [format support][support] before relying on a conversion path.

## Install

Homebrew (macOS):

```sh
brew install cadmpeg/tap/cadmpeg
```

Shell installer (macOS, Linux):

```sh
curl --proto '=https' --tlsv1.2 -LsSf \
  https://github.com/cadmpeg/cadmpeg/releases/latest/download/cadmpeg-installer.sh | sh
```

From crates.io:

```sh
cargo install cadmpeg
```

## Convert

`convert` decodes the input, checks the resulting CADIR, and exports it:

```sh
cadmpeg convert bracket.f3d -o bracket.step
cadmpeg convert bracket.f3d -o bracket.ap242.step --to step:ap242-e3
cadmpeg convert bracket.f3d -o bracket.step --reject-lossy=export
cadmpeg convert bracket.f3d -o bracket.igs --to 5.3
cadmpeg convert bracket.f3d -o bracket.3dm --to rhino:archive-80
```

### Selecting format and dialect (`--to`)

`--to` (aliases `-f`, `--format`) selects the output format and optional dialect:

- `--to rhino:archive-80` names both format and dialect. Format aliases also work (`--to 3dm:archive-80`).
- `--to step` names only the format. Same-format conversions preserve the input dialect.
- `--to 5.1` names a dialect for the format implied by the output path (`5.1` for IGES, `60` for Rhino, `ap242e3` for STEP). Bare values resolve as format names first.

Output extensions that imply a dialect select it automatically when `--to` omits one (for example, `-o assembly.usdz` selects `usd:usdz`); an explicit dialect overrides the extension. When `--to` is omitted, same-format conversions preserve the input dialect and cross-format conversions use the target format's default dialect. Run `cadmpeg dialects FORMAT` to list all dialect IDs, and `cadmpeg inspect FILE` to print a file's dialect ID.

Unwritable dialects are refused by name along with the writer's supported catalog. For IGES Compressed ASCII and Binary inputs, converting back to IGES replays the original bytes; requesting another dialect performs semantic synthesis.

Pass `--to` when the output path has no recognized extension or when writing a text format (`cadir`, `step`) to standard output:

```sh
cadmpeg convert bracket.f3d --to step > bracket.step
```

Binary outputs (`fcstd`, `f3d`, `sldprt`, `rhino`, `solidcraft`, `xt`) require `-o FILE` by default to prevent corrupting a terminal; pass `--binary-stdout` to stream binary bytes to stdout.

`--dry-run` (on `convert` and `edit`) runs the admissions, planning, validation, and strictness checks of the real run without writing any CAD file, temporary file, or decode sidecar. An existing output without `--force`, a missing output directory, an output at the input or report path, an existing secondary output, and a binary format without `-o` refuse with the exit status of the real run. Pass `-o FILE` to name the planned output paths, or `--to FORMAT` without `-o`:

```sh
cadmpeg convert bracket.f3d -o bracket.step --dry-run --report -
```

### Strictness and decode depth

By default, `convert` writes output even when validation finds errors, leaves model data untouched, and records each written error as `export:record.invalid` in the export report. Errors in domains omitted by the target format (such as feature history during STEP export) remain in the check report. If a resource cap halts validation, a note prints to stderr and the write proceeds.

| Flag | Behavior | Refusal code and stage |
| --- | --- | --- |
| `--reject-errors` | Refuses `export:record.invalid`, or halted validation checks. | `strict_export_rejected` (`export`), or `resource_limit` (`check`) |
| `--reject-empty` | Refuses exports with no geometry (`export:output.empty`). | `strict_export_rejected` (`export`) |
| `--reject-lossy[=SCOPE]` | Refuses losses at or above `--reject-lossy-floor=info\|warning\|error\|blocking` (default `info`). `SCOPE` is `decode`, `export`, or `any` (default `any`). Restored sidecar decode reports do not trigger refusal. | `strict_decode_rejected` (`decode`) or `strict_export_rejected` (`export`) |
| `--no-salvage` | Refuses decode losses that reach their strict floor. | `strict_decode_rejected` (`decode`) |

Additional decode and export flags:

- `--missing-states=geometry-true|history-true` (default `geometry-true`): controls how writers represent features whose state is absent from the document.
- `--full-decode`: forces full source decoding. By default, `convert` decodes only as deeply as the target format requires (STEP, IGES, Rhino, and Parasolid `.x_b`/`.xmt_bin` outputs decode geometry and skip design intent). Any `--reject-lossy` flag also triggers a full decode.
- `--simulation`: adds the physical records that a simulation needs and the source does not state: rigid bodies, mass and inertia, convex colliders, joints to the world for grounded parts, articulations, and a physics scene. It decodes the whole source. See [Simulation records](https://github.com/cadmpeg/cadmpeg/blob/main/docs/simulation.md).
- `--density=VALUE`: the density in kg/m³ of a body that states none, with `--simulation` (default `1000`, reported as `mechanism/density.assumed`).
- `--geometry-findings`: includes the orientation, loop-winding, and order warnings from `cadmpeg check`; these warnings change neither the output nor the exit status.

## Edit

`edit` changes parameters or the active configuration, then checks and writes the document as `convert` does. It takes the write flags of `convert` (`--reject-*`, `--missing-states`, `--geometry-findings`, `--dry-run`) and decodes the whole source:

```sh
cadmpeg edit bracket.cadir.json --set width=30mm -o bracket.edited.cadir.json --report -
cadmpeg edit bracket.cadir.json --config Machined --scope Bracket -o bracket.edited.cadir.json
cadmpeg edit bracket.cadir.json --set width=30mm -o bracket.edited.cadir.json --dry-run --report -
```

- `--set PARAM=VALUE` (repeatable): `PARAM` matches a parameter ID, unique parameter name, unique `owner.name`, or unique ID suffix, the names `query params` prints. `VALUE` is `true`, `false`, a JSON string, or a number with an optional unit (`30mm`, `30 mm`, `-3.5 deg`). `--set` takes no expression.
- `--config CONFIG`: selects a configuration by ID, unique ID suffix, or unique name. Cannot be combined with `--set`.
- `--scope SCOPE`: selects the product definition of `--config` by ID, unique ID suffix, source name, or label (optional when the document has only one design scope). Requires `--config`.
- A `--set` to the value the parameter has, or a `--config` of the active configuration, changes nothing and marks no state stale.

Check the target writer's `EDIT` column in `cadmpeg formats` (`edit_support` in `--json`). Write support alone does not guarantee that an edit survives a cache-free reopen. The default build has these tiers:

| `edit_support` | Current targets | `--set` | `--config` |
| --- | --- | --- | --- |
| `verified_history` | `cadir`, `solidcraft` | Admitted | Admitted |
| `evaluated_only` | `step`, `iges`, `rhino`, `xt`, `usd` | Refused (`edit_requires_history`) | Admitted when switching configurations leaves no exported state stale |
| `unverified_history` | `f3d`, `sldprt`, `fcstd` | Refused (`edit_target_unverified`) | Refused (`edit_target_unverified`) |

Refused edits write no CAD file, and exports also refuse `export:edit.dropped`, `export:evaluation.stale`, and `export:edit.unverified`. The same rules apply to `convert` of a CADIR file whose content differs from the digest its decode sidecar records, such as the output of `edit -o FILE.cadir.json`: the target must keep the edit. `edit` prints one line per edited value and one line of its impact on standard error.

The report's `edit` object lists:

- `applied_edits`: per `--set`, `parameter` (the ID), `name`, `requested`, `old_value`, `new_value`, and `changed`; for `--config`, `scope`, `old_configuration`, `new_configuration`, the name of each (`scope_name`, `old_configuration_name`, `new_configuration_name`), and `changed`.
- `recomputed_parameters`: the other parameters whose value changed, with `old_value` and `new_value`.
- `cleared_parameters`: the parameters whose value the edit cleared, with `old_value`.
- `removed_overrides`: the configuration and arrangement overrides that stated a value and no expression, which the edit removed: `holder` and its `id` and `holder_name`, `parameter`, `name`, and `old_value`.
- `affected_features`: the features whose states the edit invalidated, by `id` and `name`.
- `invalidated_states`: the current states and evaluations that are no longer current.

A value is `{ "value", "unit" }`. A number of a quantity kind is in the canonical unit of that kind, built from `mm`, `kg`, `rad`, and `s`. A dimensionless number, an integer, a Boolean, and a text have no `unit`.

## Inspect, dump, and check

### Inspect containers and native features

Inspect a container without decoding its model:

```sh
cadmpeg inspect bracket.f3d
cadmpeg inspect bracket.f3d --json
```

`inspect` probes container and format signatures and refuses equal-confidence format candidates by name.

Use `query features FILE` for the decoded timeline, operations, suppression, and state status. `inspect features FILE` instead scans native records without decoding the design. It prints the detected format, the scanned count, and one row per admitted feature (`ordinal`, `kind`). Only the Fusion (`.f3d`) reader currently provides this bounded scan:

```sh
cadmpeg query features corpus/freecad_fcstd/fixtures/design_history.FCStd
cadmpeg inspect features corpus/f3d/cylinder_primitive_prefixed_489.f3d
cadmpeg inspect features corpus/f3d/cylinder_primitive_prefixed_489.f3d --json
```

The scan limits source bytes, expansion, retention, time, feature count, and nesting depth. After reader selection, a limit or partial record stops the scan with exit `0`, the admitted rows, and the stop reason. A reader without a scan exits `2` and suggests `cadmpeg query features FILE`. An unrecognized file or a scan that stops before reader selection also exits `2`.

Common input admission flags:

- `--input-format` (`--from`): forces the reader and skips detection.
- `--limits desktop|service` (default `desktop`): selects the input-admission and work-budget profile.
- `--max-input-bytes N`: overrides the profile's physical input cap. `inspect find`, `strings`, `container`, `extract`, and `cmp` refuse a larger file. The read ceiling of `inspect features` is that cap plus the expansion ceiling, because the scan reads nested documents again from expanded bytes.

### Dump to CADIR JSON

```sh
cadmpeg dump bracket.f3d -o bracket.cadir.json
```

Without `-o`, or with `-o -`, artifact-producing commands write the artifact to stdout and diagnostics to stderr. An input path `-` reads stdin, up to 4 GiB, on every command that takes one input file except `query`. Formats that detection names only by their extension need `--input-format` on stdin. `query` reads a JSON artifact on `-` up to 256 MiB and rejects `--input-format` on `-` (pass a file path with `--input-format` for native formats).

The terminal shows one summary line each for decode losses, decode notes, export losses, and check entity counts. `-v` (`--verbose`) on `convert`, `edit`, `dump`, `check`, and `measure` prints the full listings.

### Check models

Validate a CADIR or native file:

```sh
cadmpeg check bracket.cadir.json
cadmpeg check bracket.f3d --json
```

- **Bounded geometry checks:** `check` runs a bounded measurement pass and reports four warning classes: non-traversal coedge rings (`ring_order`), reversed pcurve lists (`pcurve_order`), face sense versus loop winding mismatches, and conflicting closed-body volumes (`orientation`). If the pass exhausts its work allowance (narrower under `--limits service`), it emits an `info` finding (`measurement_incomplete`) with unchecked counts. These warnings leave the exit status unchanged ([measurement contract][measurement]).
- **Declared validation properties:** Stored geometric validation properties (imported from STEP and preserved in CADIR) are compared against measured values. Discrepancies beyond numeric error plus model uncertainty emit a `declared_measure` error and fail the check; unresolved targets or unavailable quantities emit warnings.
- **Container-only decode:** `--container-only` stops native decoding before geometry and records a `scope` with `model`, `design`, and `process` set to `false`. `convert` still runs on these documents and charges an empty-output loss if the writer has nothing to emit.

## Reproduce a finding

`check --report` records `input_path`, allowing `repro` to extract a self-contained fragment bundle for a single finding. `--finding` takes the `index` column of `cadmpeg query findings REPORT`:

```sh
cadmpeg check model.cadir.json --report report.json
cadmpeg repro --report report.json --finding 0 -o bundle.json
cadmpeg check --fragment bundle.json
```

`check --fragment` reads the bundle as JSON and refuses the flags of a native read (`--input-format`, `--container-only`, `--no-salvage`, `--limits`, `--max-input-bytes`).

Add `--shrink` to reduce the fragment while keeping the finding signature reproducible:

```sh
cadmpeg repro --report report.json --finding 0 -o bundle.json --shrink
cadmpeg repro --report report.json --finding 0 -o bundle.json --shrink --shrink-budget 30
cadmpeg repro --report report.json --finding 0 -o bundle.json --shrink --json
```

- `--shrink-budget SECS` (requires `--shrink`): sets a finite positive time limit in seconds (default `10`). The shrunk fragment is not guaranteed to be minimal and is not anonymized.
- Standard output reports `original_bytes`, `shrunk_bytes`, `original_records`, `shrunk_records`, `reproduced`, `finding_entity`, `reproduced_entity`, `new_findings` (with one line per finding), `budget_seconds`, and `budget_exhausted`. `--json` writes that summary under `shrink`.
- `reproduced` is `yes` when the shrunk fragment reports a finding with the rule and signature of the selected finding. `reproduced_entity` names the entity of that finding, which can differ from `finding_entity`. `new_findings` lists the findings of the shrunk fragment whose signature the unshrunk fragment does not report. `budget_exhausted` is `yes` when reduction stopped because the time budget ended.
- `--require-reproduction` exits with an error after it writes the bundle and the summary when the bundle needs more context, or when the shrunk fragment does not reproduce the finding.
- `--json` writes the summary as JSON on stdout, with or without `--shrink`: `bundle`, `incomplete_reason`, and `shrink` (`null` without `--shrink`).
- The bundle is written to `-o`. An existing output file is kept unless `--force` is passed.

## Raw byte tools

`cadmpeg inspect` provides raw byte and container subcommands that work on any file. Offsets and lengths accept decimal or `0x` hex with optional `_` separators:

```sh
cadmpeg inspect hex part.prt --offset 0x40 --len 0x80
cadmpeg inspect read part.prt --type u32 --offset 0x40
cadmpeg inspect read part.prt --type f64 --offset 0x100 --count 8 --stride 24
cadmpeg inspect find part.prt --encoding hex '4d5a??00'
cadmpeg inspect find part.prt --encoding utf16le Extrude
cadmpeg inspect strings part.prt --min 6 --encoding both
cadmpeg inspect struct part.prt --offset 0x100 --count 4 \
  --layout 'u32le:id,pad4,f64le:x,f64le:y,f64le:z'
cadmpeg inspect container part.f3d
cadmpeg inspect extract part.f3d 'Design/Streams.dat' -o streams.dat
cadmpeg inspect cmp probe-a.prt probe-b.prt
cadmpeg inspect cmp corpus/f3d/compute_identical.f3d corpus/f3d/compute_optimized.f3d
cadmpeg inspect cmp corpus/f3d/compute_identical.f3d corpus/f3d/compute_optimized.f3d --bytes
```

Key options and aliases:

- `read`: `--endian le|be` (default `le`), `--count N` (`-n`), `--stride N` (`--step`, defaults to scalar width).
- `find`: `--encoding hex|ascii|utf16le` (`??` acts as a hex byte wildcard), `--max N` (`0` for unlimited), `--context N`.
- Common aliases: `--length` for `--len`, `--min-len` / `--min-length` for `--min`, `--start` for `--offset`, `--input FILE` for single-file inputs. `cadmpeg inspect bytes <tool>` is equivalent to `cadmpeg inspect <tool>`.
- Pass `./hex` (or another relative path) if a filename collides with a subcommand name.

### Struct layout syntax (`--layout`)

`--layout` takes a comma-separated field list with no implicit alignment:

| Field | Meaning |
| --- | --- |
| `u8`, `i8` | One byte (no endianness suffix). |
| `u16le`, `i32be`, `f64le`, ... | Multi-byte scalar (`le` or `be` required). |
| `bytesN` | `N` raw bytes printed in hex. |
| `padN` | `N` skipped bytes (unnamed). |

Any field except `padN` accepts `:name`; unnamed fields default to `f<index>`. `struct --count N` fails if the run passes end of file.

### Containers and byte comparison

- `inspect container` lists ZIP (`header/data/packed/unpacked/method/crc32/name`) and CFB (`id/kind/size/alloc/path`) members, single-quoting names so brackets in `.f3d` paths remain shell-safe. Other container formats are summarized by `cadmpeg inspect FILE`. When the ZIP central directory does not read, the members come from their local headers: a note on standard error, or `directory_recovered` in `--json`, gives the reason.
- `inspect extract FILE MEMBER` writes one decompressed, CRC-checked ZIP entry or CFB stream to `-o FILE` or stdout using exact member-name matching.
- `inspect cmp A B` compares the members of two ZIP files or two CFB files when both inputs are the same container kind, and the raw bytes otherwise. `--bytes` forces the byte comparison.
  - Byte mode reports the first differing offset, the total differing bytes, and the differing spans.
  - Member mode matches ZIP entries, CFB streams, and non-root CFB storages by exact name (storages have no bytes; the root storage is excluded). Stored and deflated copies with identical decompressed bytes match, ignoring entry order, ZIP timestamps, header offsets, and CFB sector layout. Text output reports unchanged, changed, added, and removed counts and lists only differing members.
  - `--gap N` joins differing spans separated by at most `N` equal bytes (default `8`). `--max-runs N` prints at most `N` spans (default `32`, `0` prints all), per changed member in member mode. `--context N` dumps `N` bytes around the first difference (default `32`), per changed member in member mode.
  - Both modes print one `verdict:` line, `identical` or `differ`. `--json` prints the versioned `inspect` report with `mode` (`bytes` or `members`), readable with `cadmpeg query summary -`.
  - A container that cannot be read is named in the error, with the hint that `--bytes` compares the raw bytes.
  - Exits `0` when the inputs match, `1` when a byte, a length, or a member differs or a member is added or removed, and `2` on an operational error.

## Compare models

`diff` compares two decoded models structurally (units, tolerances, arena membership, and entity fields) and exits `1` when they differ:

```sh
cadmpeg diff before.cadir.json after.cadir.json
cadmpeg diff before.f3d after.f3d --json
```

### Geometry comparison (`--geometry`)

`diff --geometry` measures all bodies in model space and matches them without entity IDs:

```sh
cadmpeg convert part.step -o part_rt.step --to step:ap242-e3
cadmpeg diff part.step part_rt.step --geometry
cadmpeg diff part.step part_rt.step --geometry --tsv
```

- Compares area, volume, centroid, bounding box, shell closure, and orientation within combined value errors plus a relative floor (`--geometry-tolerance REL`, default `1e-9`), within a pair allowance scaled by `--limits`. See [docs/measurement.md][measurement].
- Bodies without a geometric match fall back to signature pairing (kind, counts, and faces per surface kind), marked `(signature)` in text, `signature_pair` in `--tsv`, and `pairing: "signature"` in `--json`.
- If a paired body has a face refused by the tessellator or whose refinement stops early, text output and `geometry.surface_diagnostics` list the face ID and reason, with cause `compare.surface-unverified`.
- `--tsv` prints one row per value; `--json` attaches a `geometry` section.

### Design comparison (`--design`)

`diff --design` compares resolved parameters and features without entity IDs at design depth:

```sh
cadmpeg diff A B --design
cadmpeg diff A B --design --json
```

- **Resolution:** Each side resolves as `query params` and `query features` do: each scope's active configuration, else its base with its active arrangements in force.
- **Depth requirement:** An input whose recorded scope excludes design is refused (`insufficient_depth`, exit `1`), and the refusal names that input.
- **Scope matching:** One scope on each side matches regardless of label; multiple scopes match only when all product-definition labels are unique and both label sets match (reported as `scope::name`).
- **Parameter matching:** A parameter matches by the name that selects it in `edit --set` and `query dependents --parameter`: its name where the scope holds that name once, else `owner.name` where that is unique.
- **Feature matching:** A feature matches by a name its timeline holds once. A parameter or feature with no such name matches the record of the other side with the same ID. A record that still has no partner makes correspondence `inconclusive`. Each match compares resolved value, parameter kind, operation family, and suppression state. An unknown suppression agrees with any.
- **Value tolerance:** Two cached numbers agree when they differ by at most `1e-9` in the canonical unit of their kind, or by at most `1e-6` times the larger magnitude. Integers, Booleans, and texts agree only when equal.
- **Values and expressions:** Values print in the parameter's unit, as `query params` prints them. Two uncached parameters agree when their expression texts are equal and non-empty, or both empty with equal definitions; differing expressions with no cached value yield `inconclusive` (`design.uncached-parameter`). Differing expressions with equal resolved values emit a note without affecting the verdict.
- **Mismatches and caveats:** Comparing a parametric feature tree against an import, stored, or native-only tree produces `disagree` even when features are unnamed. An `agree` verdict matches only the resolved projection; verify identical rebuild behavior with an edit and rebuild.

An `inconclusive` verdict names one or more reason codes:

| Code | Cause | Next step |
| --- | --- | --- |
| `design.no-history` | Neither input has parameters or timeline features. | Compare the geometry with `--geometry`. |
| `design.ambiguous-parameter` | A parameter has no unique name in its scope and no partner with its ID. | Compare the named rows of `query params`. |
| `design.uncached-parameter` | Both parameters have no cached value, and their expressions or definitions differ. | Compare the named rows of `query params`. |
| `design.ambiguous-feature` | A feature has no unique name and no partner with its ID, or the feature trees do not align. | Compare the named rows of `query features`. |
| `design.ambiguous-scope` | The scope counts differ, or more than one scope has no unique label. | Compare the scopes of `query history`. |
| `design.feature-order` | The same features occur in a different timeline order. | Compare the named rows of `query features`. |

The text output prints the matched and unmatched counts, each parameter and feature that differs, one line per reason with at most ten subjects and the next step, and a last line `verdict: VERDICT` with the reason codes in parentheses when there are any. Beside `--geometry` that line starts with `design verdict:`. The JSON `design` object holds:

- `verdict`: `agree`, `disagree`, or `inconclusive`.
- `inconclusive_reasons`: one object per reason with `code`, `subjects` (the names it applies to), and `next_step`.
- `notes`: text notes, such as an expression that differs while the values agree.
- `parameters`: `matched` rows (`name`, `a_value`, `b_value`, `a_unit`, `b_unit`, `a_expr`, `b_expr`, `expression_differs`, `value_agrees`, `kind_agrees`), and the names `only_in_a` and `only_in_b`. A value is a number in its unit, an integer, a Boolean, a text, or `null`.
- `features`: `matched` rows (`name`, `a_family`, `b_family`, `family_agrees`, `a_suppressed`, `b_suppressed`, `suppression_agrees`), and `only_in_a` and `only_in_b` rows (`name`, `family`, `suppressed`). An unknown suppression is `null`.

### Verdicts and combined mode

`diff A B --geometry --design` runs both comparisons. The text prints a `geometry verdict` line, a `design verdict` line, and the combined `verdict` line last. `--tsv` stays geometry-only and conflicts with `--design`. `--json` and `--report FILE` add a `design` object. The JSON report always has a top-level `verdict`; a structural `diff` gives `agree` where the documents do not differ. `different` is `true` only for `disagree`:

| Verdict | Meaning | Combined (`--geometry --design`) rule | Exit code |
| --- | --- | --- | --- |
| `agree` | Compared projections match within tolerances. | Returned only when both `--geometry` and `--design` agree. | `0` |
| `disagree` | Compared projections differ. | Returned if either `--geometry` or `--design` disagrees. | `1` |
| `inconclusive` | Correspondence cannot be established or verified. | Returned when neither disagrees and at least one is inconclusive. | `1` |

## Measure models

`measure` computes geometric properties in model space (or occurrence space):

```sh
cadmpeg measure part.step
cadmpeg measure part.step --faces --kind cylinder --tsv
cadmpeg measure part.step --face face#46 --json
cadmpeg measure part.step --mesh --chord 0.01 --angle 0.25
cadmpeg measure part.step --mesh --tsv
cadmpeg measure corpus/f3d/timeline_suppressed_rolled.f3d --evaluation after-260
```

### Selection and filtering

- **Default (no entity selector):** one row per body plus document totals.
- **Entity selectors:** `--face ID`, `--edge ID`, `--faces`, `--edges`, and `--surface ID` (carrier parameters and referencing faces/bodies). IDs accept exact strings or unique suffixes.
- **Scope filters:** `--body ID`, `--kind KIND[,KIND...]`, and `--radius RANGE` (`MIN..MAX`, `MIN..`, `..MAX`, or `R`) filter face rows.
- **Assemblies:** `--occurrence ID` measures a prototype subtree in assembly occurrence space (repeat outermost-first when a subassembly appears multiple times, e.g. `--occurrence SUB --occurrence PART`; unplaceable spaces omit rows and report unavailable totals with a reason). `--instances` (mutually exclusive with `--occurrence`) enumerates every active, non-suppressed instance from root definitions (plus root-owned and unlisted bodies), places each body by its occurrence chain and transform, and totals area, closed volume, and bounding box across all instances.
- **Historical states and configs:** `--evaluation ID` (exact ID or unique suffix) measures a stored evaluation; `--config CONFIG` (exact ID, unique name, or unique ID suffix, with `--scope SCOPE` when multiple scopes match) measures a configuration. Both options and `--reject-stale` load at design depth instead of the default geometry depth (`--evaluation` and `--config` conflict). A document that records no design depth refuses them (`insufficient_depth`, exit `1`), and the refusal names the input. An evaluation replaces the geometry of the document: when it holds fewer bodies than the document, a note on stderr gives both counts.

### Output quantities and formats

- **Face rows:** carrier kind and parameters, trimmed area, boundary and seam lengths, bounding box, loop roles, and orientation.
- **Body rows:** area, closed volume, centroid, second moments of volume about the centroid (`mm^5`) with principal moments and axes, and with `--density VALUE` (`kg/m^3`), mass (`kg`) and inertia tensor about the centroid (`kg*mm^2`). Every value carries unit, method, numeric error, and model uncertainty, or an unavailable reason code ([measurement contract][measurement]).
- **Formats and flags:** `--tsv` prints a single unit-labeled table (`space`, `occurrence`, `unstated_placement`, and `unsettled_by` columns; `carrier_placement` on surfaces) and accepts at most one row level: faces (`--face`, `--faces`, `--kind`, `--radius`), edges (`--edge`, `--edges`), or surfaces (`--surface`). With `--mesh`, `--tsv` prints the mesh table in place of the measure table. `--json` writes the versioned envelope to stdout; `--report FILE` writes it to a file. `--limits service` applies a smaller work allowance. Documents without model geometry charge `measure:output.empty`, which `--reject-empty` refuses with `strict_measure_rejected`.

### State status (`--evaluation`, `--config`, `--reject-stale`)

With `--evaluation` or `--config`, text output prints `state: {kind} {id} at {position} ({status})` and JSON adds `measure.state` (`kind`, `id`, `scope`, `position`, `status`), while TSV keeps its columns. `position` is the timeline position of an evaluation, as `query history` prints it, and is absent from the text and `null` in JSON for a configuration:

| Status | Default behavior | With `--reject-stale` |
| --- | --- | --- |
| `current` | Exits `0` with no warning. | Exits `0`. |
| `stale`, `failed`, `none` | Prints a warning to stderr and exits `0`. | Exits `1` with `stale_state_rejected`. |

Without `--evaluation` or `--config`, `measure` measures the document as loaded. When a scope's current state is not `current`, such as after `edit`, a warning on stderr names the scope and the status, because the stored geometry can lag the design. `--reject-stale` alone then exits `1` with `stale_state_rejected`.

### Surface tessellation (`--mesh`)

`--mesh` tessellates every body in scope and writes `measure.mesh`:

- **Tolerances:** `--chord FLOAT` sets chord deviation in model length units (default `0.01`); `--angle FLOAT` sets angular tolerance in radians (default `0.25`). Both require `--mesh` and must be finite and greater than `0` (invalid values exit `2`).
- **Face rows and summary:** Each row includes `body`, `face`, `status` (`meshed`, `exhausted`, or `refused`), `triangles`, `vertices`, `max_boundary_deviation` (when meshed), and `reason` (when refused or refinement stops early). An exhausted face's `reason` names the limit that stopped refinement: the vertex limit of one face mesh, or a triangle too small to split or an edge at its sample limit. `mesh.summary` counts total faces, each status, triangles, and vertices; `mesh.chord` and `mesh.angle` record the tolerances.
- **Scope and output:** `--body`, `--occurrence`, and `--instances` limit the tessellated bodies, while `--face`, `--edge`, and `--surface` leave those bodies in the mesh. Refused faces still exit `0`. Mesh details appear in text and JSON output. `--tsv` prints one row per face with the columns `body`, `face`, `status`, `triangles`, `vertices`, `max_boundary_deviation`, and `reason`.

## Inputs and outputs

Built-in decoders detect formats by content, covering `.f3d`/`.f3z`, `.FCStd`, `.ipt`/`.iam`, `.sldprt`/`.sldasm`, `.3dm`, `.CATPart`, IGES, STEP, bare ASM/ACIS (`.sat`/`.smt`/`.smb`/`.sab`), Parasolid (`.x_b`/`.x_t`/`.xmt_bin`/`.xmt_txt`), NX `.prt`, Creo `.prt`, Creo View `.pvz`, SolidWorks eDrawings `.eprt`/`.easm`/`.edrw`, Alibre `.AD_PRT`/`.AD_ASM`, Solid Edge `.par`/`.psm`/`.asm`, IronCAD `.ics`, Onshape bundles, OpenUSD (`.usda`/`.usdc`/`.usdz`), SolidCraft (`.solidcraft`/`.sc`), and CADIR JSON.

- Pass `--input-format` (`--from`) to bypass format detection.
- Single-file commands accept `--input FILE` as an alias for the positional input; two-file commands (`diff`, `inspect cmp`, `inspect extract`) and `query` views require positional arguments.

Output formats:

- `cadir` (alias `json`): canonical CADIR JSON.
- `step`, `iges`, `usd`, `xt`: ISO 10303-21 Part 21, IGES Fixed ASCII, OpenUSD layers/packages, and Parasolid binary transmit.
- `fcstd`, `f3d`, `rhino`, `sldprt`, `solidcraft`: native writers for their supported subsets.

Run `cadmpeg formats` to list compiled readers, compiled writers, and extensions. The `EDIT` column and the `edit_support` JSON field state the edit support of the writer: `verified_history`, `unverified_history`, `evaluated_only`, or `no` (`null` in JSON). Each `formats --json` row names its format as `format` and lists `write_targets`, `default_write_target`, and `declared_dialect_count`; `dialects --json` uses the same field names. Run `cadmpeg dialects [FORMAT] [--json]` to list each declared dialect with `declared_read`, `declared_write`, and `compiled_write_target`.

Each output file is written atomically. Multi-file writers (such as SolidWorks) write the root to `-o FILE` and additional definitions to `<stem>-<n>.<ext>` alongside it; they refuse stdout and write files individually. Existing outputs and inputs are preserved unless `--force` is passed, and an explicit `--to` overrides a conflicting output extension with a warning.

## Reports and contract

Pass `--report FILE` to `dump`, `convert`, or `edit` to save a versioned JSON report covering decode, check, and export stages. `--report -` writes the report to stdout when the CAD output goes to `-o FILE` or during `--dry-run`; when CAD output goes to stdout, `--report -` exits `2`.

```sh
cadmpeg convert bracket.f3d -o bracket.step --report bracket.conversion.json
cadmpeg dump bracket.f3d -o bracket.cadir.json --report -
```

- `inspect`, `check`, `diff`, and `measure` produce no separate CAD artifact and accept `--json` (stdout) or `--report FILE`; `--report -` is refused because stdout already carries their primary result.
- When loading CADIR JSON with a matching decode sidecar, `read_report` contains the current read's losses, `decode_report` contains the original decode report, and stale sidecars populate `sidecar_stale`. In `diff` reports, per-input reports appear in `inputs` in argument order.
- A `--dry-run` report of `convert` or `edit` sets `dry_run` to `true`, lists `planned_outputs` (the decode sidecar of a CADIR output included), and includes the planned `export` report. A report of a real run lists `written_outputs`: each file's `path`, `kind` (`cad`, `companion` for a file that a CAD file names, such as a mesh, or `decode_sidecar`), and `sha256` for the first two and `entities` for a CAD file.
- `status` is `ok` (exit `0`), `refused` (exit `1`), or `failed` (exit `2`). A `failed` report of a typed failure, such as `decode_failed`, `encode_failed`, or `resource_limit`, holds the `refusal` object. `dump`, `convert`, and `edit` also write a `failed` report for any other failure, with `error` set to its message, except when the report destination itself is refused.

Report guarantees:

- Every report carries `ir_version`. Within a version, releases only add fields or enum values; consumers ignore unknown keys.
- Unreached stages are `null` or absent; refused and failed runs may contain only the header, `status`, and `refusal` or `error`.
- `message` and `notes` are human-readable and may change between releases.
- `check --report FILE` includes `input_path`; `check --json` omits it.
- `query` accepts reports matching its own `ir_version`.

## Query reports and CADIR

`query` projects views from command reports, CADIR documents, `<stem>.fidelity.json` sidecars, or native CAD files (decoded at design depth) without `jq`. Pass `-` to read stdin, or `--json` for the versioned JSON envelope.

### Examples by task

Inspect reports, findings, losses, and coverage:

```sh
cadmpeg check bracket.f3d --report report.json
cadmpeg query summary report.json
cadmpeg query findings report.json
cadmpeg query losses report.json
cadmpeg query coverage report.json
```

Inspect how a writer maps CADIR features to target features. `query lowering` reads the optional `export.lowering` section of a `convert` or `edit` report, including a dry run. `--freeze-boundaries` shows which feature triggered each freeze and which upstream links it cut.

The SolidCraft writer and FreeCAD parametric synthesis report feature mappings. A FreeCAD archive patch does not. An `editable` feature in a report does not change the target's `EDIT` tier.

The `history.sc` example needs the `step` feature (enabled by default). The SolidCraft writer uses the STEP exporter to freeze geometry.

```sh
cadmpeg convert corpus/freecad_fcstd/fixtures/design_history.FCStd -o history.FCStd \
  --dry-run --report - | cadmpeg query lowering - --json
cadmpeg convert corpus/freecad_fcstd/fixtures/design_history.FCStd -o history.sc \
  --dry-run --report - | cadmpeg query lowering - --freeze-boundaries
cadmpeg edit corpus/f3d/join_absorbs_new_body.f3d --set d9=4mm -o join.sc --to solidcraft:json-v87 \
  --dry-run --report - | cadmpeg query lowering -
```

Inspect arena counts, records, and group aggregations:

```sh
cadmpeg query counts corpus/alibre/box.stp
cadmpeg query summary corpus/alibre/box.stp --from step
cadmpeg query item bracket.cadir.json geometry.faces FACE_ID
cadmpeg query item bracket.cadir.json --arena faces FACE_ID
cadmpeg query item corpus/alibre/box.stp --arena faces --all
cadmpeg query item corpus/alibre/box.stp geometry.faces --where sense=forward --head 5
cadmpeg query group corpus/alibre/box.stp geometry.coedges --by sense
cadmpeg query group corpus/alibre/box.stp --arena coedges --by sense
cadmpeg query group corpus/alibre/box.stp geometry.faces --by sense --where sense=forward --json
```

Traverse references, join arenas, and trace parameter/feature dependents:

```sh
cadmpeg query graph bracket.cadir.json design.features ID --hops 1
cadmpeg query graph bracket.cadir.json --arena bodies ID --reverse --hops 3
cadmpeg query join bracket.cadir.json model.occurrences model.product_definitions \
  --left-key prototype --right-key id
cadmpeg query dependents corpus/f3d/join_absorbs_new_body.f3d --parameter d9
cadmpeg query dependents corpus/f3d/join_absorbs_new_body.f3d --feature Extrude3 --upstream
```

Inspect design parameters, features, history, and assembly BOMs:

```sh
cadmpeg query params corpus/f3d/join_absorbs_new_body.f3d
cadmpeg query params bracket.cadir.json --scope SCOPE --config CONFIG
cadmpeg query features corpus/f3d/timeline_group_suppressed.f3d
cadmpeg query history corpus/f3d/timeline_suppressed_rolled.f3d
cadmpeg query assembly corpus/alibre/asm_nested.AD_ASM
cadmpeg query assembly corpus/alibre/asm_nested.AD_ASM --bom
```

Inspect schemas, format catalogs, and retained fidelity streams:

```sh
cadmpeg query schema types design.features
cadmpeg query schema --raw
cadmpeg query schema sidecar --raw
cadmpeg query schema file part.cadir.json native.nx.class_definitions
cadmpeg dialects step --json | cadmpeg query summary -
cadmpeg query fidelity part.cadir.fidelity.json --stream S -o s.bin
```

### Supported views

| View | Accepted inputs | Output | Notes |
| --- | --- | --- | --- |
| `summary` | Report, CADIR, sidecar, native CAD | TSV | Also accepts `formats --json`, `dialects --json`, `inspect cmp --json`, and `measure --json`. A native file shows its decode loss count and each dialect once. A `--from cadir` read of a CADIR file gives the same summary as detection. A report shows its `dry_run`, `planned_outputs`, and `edit` sections, and names each other top-level section with its size. TSV prints a structured value as flat text; `--json` keeps the structure. |
| `counts` (`arenas`) | Report, CADIR, native CAD | TSV | Lists arena sizes across `geometry`, `model`, `design`, `process`, and `native.<codec>`, or `entity_counts` on a check report. |
| `item` (`record`) | CADIR, native CAD | JSON (or TSV with `--fields`) | Looks up records by exact ID or unique suffix across `<home>.<arena>` or `native.<codec>.<arena>` (positional ARENA or `--arena ARENA`). A unique bare `<arena>` name resolves to its home (including `names` for `design.names`); ambiguous bare names `features`, `parameters`, and `programs` require `design.<name>` or `process.<name>`. With no ID, prints the first record (with a stderr note when more exist), or every record that matches `--where`; `--head N` prints the first `N` and `--all` prints every record. |
| `group` | CADIR, native CAD | TSV | Counts records in one arena (positional ARENA or `--arena ARENA`) by the scalar at `--by PATH`. |
| `graph` | CADIR, native CAD | JSON | Walks ID references from positional ARENA or `--arena ARENA` (`--hops N` default `1`, `0` starts only; `--follow PATH,...`; `--reverse`; `--max-paths` default `10000` truncates with stderr note and exits `0`). |
| `join` | CADIR, native CAD | JSON | Matches two arenas on `--left-key` and `--right-key` (`matched`, `unmatched`, or `all`). Keys compare as in `group`: equal numbers match in any written form, and a text matches no number. A path that reaches no value in any record is refused. `--right-file` joins across two documents (`--from-right` / `--input-format-right` forces its format). |
| `schema` | Compile-time, sidecar, CADIR, native CAD | TSV / JSON Schema | `schema` and `schema types [ARENA]` print neutral IR types; `schema sidecar` prints sidecar shape; `schema file FILE [ARENA]` (or `--arena ARENA`) infers paths, types, samples, and `relation` (`id`, `ref`, `refs`). `--raw` prints compiled JSON Schema without an envelope (conflicts with `--json`; refused with an arena name or `schema file`). |
| `coverage`, `losses` | Report, decode sidecar | TSV | Projects decode coverage or codec losses. `losses --json` adds `entity`, the ID of the record a loss is about, where the loss states one. |
| `findings` | `check` or `convert` report | TSV | Projects validation findings. `index` is the finding's position in the report, the value `repro --finding` takes. |
| `fidelity` | Decode sidecar | TSV / raw bytes | Lists retained source records; `--stream NAME -o FILE` reassembles that stream byte-exactly and refuses gapped or extent-only records. |
| `lowering` | `convert` / `edit` report | TSV | Lists `editable`, `frozen`, or `omitted` per reported feature. `--freeze-boundaries` lists boundaries instead. Without lowering data, prints the header and a note on stderr, exit `0`. `--json` distinguishes absent data (`payload.reported: false`) from a reported empty list. A refused report states its refusal. Native CAD files and reports without `export` exit `2`. |
| `params` | CADIR, native CAD | TSV | One row per parameter, grouped by `owner` (the feature, container, or attribute that holds it) in timeline order. Each scope resolves its active configuration, else its base with its active arrangements in force; `--scope` and `--config` select by ID, name, or unique suffix. `value_kind` is the value kind; `value` is in `unit` with twelve significant digits, in exponent form below 1e-5 and from 1e12. `driver` is `expression`, `driven`, `assigned`, or `unset`; `overridden` is `yes` when a configuration or an arrangement in force states the parameter. |
| `features` | CADIR, native CAD | TSV | Timeline order of decoded design (omits unplaced features). Columns are `scope`, `container`, `ordinal`, `id`, `name`, `operation`, `suppressed`, `rolled_back`, and `status`. `suppressed` is `yes`, `no`, or `unknown` where no level states it. `status` is the status of the stored state after the feature, from an evaluation or the scope's current state: `current`, `stale`, `failed`, `stateless`, or `none`. Unlike `inspect features`, reads decoded design rather than running a bounded native scan. |
| `history` | CADIR, native CAD | TSV | Scope order, then timeline position. `kind` is `current_state` or `evaluation`; `name` is the feature the position follows. `bodies` counts the bodies of the resolved state and is empty where the evaluation stores no content or its base chain does not resolve. `base_depth` is `0` for a current state or an evaluation with no content, and empty on a cycle or a missing evaluation. |
| `assembly` | CADIR, native CAD | TSV | Walks from each root product definition and from one definition of each placement cycle that no root reaches, or from the definition `--scope` names. A table of more than 1048576 placed occurrences or 1024 levels is refused. `--config` applies to occurrences whose owner scope contains it. Columns include `id` and `name` of the occurrence; `path` joins occurrence IDs with ` > ` in TSV and is an array in JSON. `suppressed` and `visible` are `unknown` where no record states them. `suppressed` is also `yes` for an occurrence that a feature after the rollback creates. `transform_kind` is `identity`, `rigid`, `similarity`, or `affine`, within single-precision tolerance. `--bom` prints `count` and `active_count` (instances not known to be suppressed) per prototype. |
| `dependents` | CADIR, native CAD | TSV | Resolves canonical expression `$i`/`@i` references, `StateRead` anchors, timeline order, owned sketch/sheet rollup, and config/occurrence overrides from `--parameter` or `--feature`. The default lists what reads the seed: the evaluations and current states that an edit of the seed makes stale. `--upstream` lists what the seed reads, without the seed's own output state. `--scope` limits the seed and every row to one product definition. |

For native decodes inside `query`, native format detection runs first (override with `--input-format` / `--from`, `--limits desktop|service`, `--max-input-bytes N`). An unrecognized JSON object is parsed as a CADIR document, command report, or decode sidecar, ignoring any leading UTF-8 BOM.

In the `params`, `features`, `history`, `assembly`, and `dependents` views, a JSON flag is a Boolean, a count or a value is a number, and an absent or unknown value is `null`. TSV prints `yes`, `no`, or `unknown` for a flag and an empty cell for an absent value.

Empty or unreached sections, and a filter with no match, print the header, log a note to stderr, and exit `0`. Views incompatible with the input artifact exit `2` and name the command that produces the required artifact. TSV cells escape backslash, tab, newline, and carriage return as `\\`, `\t`, `\n`, and `\r`.

### Item filtering (`--where`) and grouping (`--by`)

In `item` and `group`, `--where PATH=VALUE` (repeatable; all predicates must match) filters records before `--head N`:

- Unquoted `null`, `true`, `false`, and finite JSON numbers are typed (`1` matches `1.0`); any other unquoted text is a string.
- Double-quoted values are always JSON strings (`"true"`, `"null"`, `"42"`, `""`).
- A missing field matches nothing, including `null`. A path step through an array reads that key of each element; the predicate holds when one of the values matches.
- A path that reaches no value in any record of the arena exits `2` and lists the fields the records carry. This holds for `--where`, `--fields`, and `--by`. Every path that `query schema file` lists selects and groups.
- In `item`, `--where` without an ID returns every match, `--all` prints every record (conflicts with `--head` and record IDs), and omitting IDs, `--where`, `--head`, and `--all` prints the first record with a stderr note when more exist. An existing ID that fails `--where` exits `2` with an error naming the record. `--fields a,b.c` projects TSV columns.
- A filter with no match prints the header and `(no matching records)` on stderr.

In `group --by PATH`, TSV columns are `value`, `kind`, and `count`, sorted by count descending, then kind, then value text. A record counts once in each distinct value its path reaches. `--json` outputs `total_records`, `matched_records`, and `groups` (`value`, `kind`, `count`):

| `kind` | TSV `value` | Notes |
| --- | --- | --- |
| `string` | String text | Distinct from special spellings like `<missing>` or `null`. |
| `number` | Numeric text | `1` and `1.0` share a group. |
| `boolean` | `true` or `false` | Boolean scalar. |
| `null` | `null` | Explicit JSON `null`. |
| `missing` | `<missing>` | Field absent from record. |
| `array` | `<array>` | JSON array value. |
| `object` | `<object>` | JSON object value. |

## Exit status

| Exit code | Meaning | Commands and conditions |
| --- | --- | --- |
| `0` | Success / positive verdict | Completed non-verdict commands (`dump`, `query`, `measure`, `inspect` except `cmp`, including `measure` with unavailable quantities or refused mesh faces, and `inspect features` hitting a budget ceiling), plus positive verdicts on `convert`, `edit`, `check`, `diff`, and `inspect cmp`. |
| `1` | Negative verdict or semantic refusal | `convert` (refused write), `edit` (`edit_rejected`, `edit_requires_history`, `edit_target_unverified`, `strict_export_rejected`), `check` (failed check), `diff` (models differ, `inconclusive`, or `insufficient_depth` on container-depth input), `inspect cmp` (differences found), `dump` (`strict_decode_rejected`, `unsupported_dialect`), `measure` (`strict_decode_rejected`, `unsupported_dialect`, `strict_measure_rejected`, `stale_state_rejected`, `insufficient_depth`). |
| `2` | Operational error | Invalid arguments, unrecognized input format, decode/encode failure, I/O error, `--report -` when CAD output goes to stdout, incompatible `query` view, a `query` field path that reaches no value, or `inspect features` without a bounded scan or before reader selection. |

Run `cadmpeg help <command>` for full command options.

## Documentation

- [Format support][support]
- [Architecture][architecture]
- [Contributing][contributing]
- [Clean-room and legal policy][legal]
- [Repository][repo]

Requires Rust 1.89 or later. Licensed under Apache-2.0.

[architecture]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/architecture.md
[contributing]: https://github.com/cadmpeg/cadmpeg/blob/main/CONTRIBUTING.md
[legal]: https://github.com/cadmpeg/cadmpeg/blob/main/LEGAL.md
[measurement]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/measurement.md
[repo]: https://github.com/cadmpeg/cadmpeg
[support]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md

### SolidWorks metadata copy

`cadmpeg scrub INPUT -o OUTPUT --report REPORT.json` patches supported OLE
summary and custom property values. Output and report must be new files. The
command compares decoded geometry and the complete design before writing the
copy. A difference refuses the copy. The JSON lists changed field addresses
without old values and lists unchecked content. Exit 1 means unchecked content
remains. The first slice always reports `clean: false`; it cannot certify a file
for publication. Block containers, XML property carriers, property dictionaries,
reference paths and previews require further coverage. Protect the report: its
stream names come from the source document.
