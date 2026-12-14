# cadmpeg

Command-line tool for inspecting native CAD containers, dumping models to CADIR JSON, validating and measuring geometry, comparing models, converting across formats, and editing parameters and configurations.

Supported export formats include CADIR JSON, STEP Part 21 (AP203, AP214, AP242), IGES Fixed ASCII (4.0 through 5.3), OpenUSD (USDA, USDC, USDZ), and supported native subsets of `.FCStd`, `.f3d`, `.sldprt`, and `.3dm`.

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

- `--to rhino:archive-80` names both format and dialect. Format aliases work too (`--to 3dm:archive-80`).
- `--to step` names the format only. Same-format conversions preserve the input dialect.
- `--to 5.1` names a dialect for the format implied by the output path (`5.1` for IGES, `60` for Rhino, `ap242e3` for STEP). Bare values resolve as format names first.

Output extensions that imply a dialect select it when `--to` omits one (for example, `-o assembly.usdz` selects `usd:usdz`). An explicit dialect overrides the extension.

When `--to` is omitted, same-format conversion keeps the input dialect and cross-format conversion uses the target format's default dialect. Run `cadmpeg dialects FORMAT` to list all dialect IDs, and `cadmpeg inspect FILE` to print the dialect ID of a file.

Unwritable dialects are refused by name along with the writer's supported catalog. For IGES Compressed ASCII and Binary inputs, converting back to IGES replays the original bytes; requesting a different dialect performs semantic synthesis.

Pass `--to` when the output path has no recognized extension or when writing a text format (`cadir`, `step`) to standard output:

```sh
cadmpeg convert bracket.f3d --to step > bracket.step
```

Binary outputs (`fcstd`, `f3d`, `sldprt`, `rhino`) require `-o FILE` by default to prevent accidental terminal output; pass `--binary-stdout` for a binary pipe.

`--dry-run` runs the same admissions, plan, and strictness refusals as the real run, then writes no CAD file, temporary file, or decode sidecar. An existing output without `--force`, a missing output directory, an output at the input or report path, and a binary format without `-o` refuse as they do without `--dry-run`. `-o FILE` names the planned output paths. Without `-o`, pass `--to FORMAT`.

```sh
cadmpeg convert bracket.f3d -o bracket.step --dry-run --report -
```

### Strictness and decode depth

By default, `convert` writes output even when validation finds errors, leaves model data untouched, and records each written error as `export:record.invalid` in the export report. Errors in domains the target format omits (such as feature history during STEP export) stay in the check report. If a resource cap halts validation, a note prints to stderr and the write proceeds.

Strictness flags refuse writes without creating output and report the refusing loss:

- `--reject-errors`: refuse `export:record.invalid`, and refuse halted checks with `resource_limit` at stage `check`.
- `--reject-empty`: refuse `export:output.empty`.
- `--reject-lossy[=decode|export|any]`: refuse any loss at or above `--reject-lossy-floor=info|warning|error|blocking` (default `info`) in the selected stage. Bare `--reject-lossy` defaults to `any`. A restored sidecar's decode report does not trigger refusal.
- `--no-salvage`: refuse decode losses that reach their strict floor.

Decode refusals report `strict_decode_rejected` at stage `decode`; write refusals report `strict_export_rejected` at stage `export`. `--missing-states=geometry-true|history-true` (default `geometry-true`) controls how writers represent features whose state the document omits.

`convert` decodes only as deeply as the output requires: STEP, IGES, and Rhino outputs decode geometry and skip design intent. Pass `--full-decode` (or any `--reject-lossy` flag) to decode the full source.

`convert` checks the document before it writes, but runs only the measurement findings that can be errors (declared-quantity comparisons). Pass `--geometry-findings` to add the orientation, order and closure findings that `cadmpeg check` reports; they are warnings and change neither the output nor the exit status.

## Edit

`edit` changes parameters or the active configuration, then checks and writes the document as `convert` does. It takes the `--reject-*`, `--missing-states`, `--geometry-findings`, and `--dry-run` flags of `convert`, and decodes the whole source:

```sh
cadmpeg edit bracket.cadir.json --set width=30mm -o bracket.edited.cadir.json --report -
cadmpeg edit bracket.cadir.json --config Machined --scope Bracket -o bracket.edited.cadir.json
cadmpeg edit bracket.cadir.json --set width=30mm -o bracket.edited.cadir.json --dry-run --report -
```

`--set PARAM=VALUE` may repeat. `PARAM` is a parameter id, one unique id suffix, or one unique parameter name. `VALUE` is `true`, `false`, a JSON string, or a number with an optional unit (`30mm`, `30 mm`, `-3.5 deg`); `--set` takes no expression. `--config CONFIG` selects a configuration by id, unique id suffix, or unique name. `--scope SCOPE` selects the product definition of `--config` by id, unique id suffix, source name, or label. One design scope selects that scope. `--set` and `--config` cannot be combined, and `--scope` requires `--config`. A `--set` to the value the parameter has, or a `--config` of the active configuration, changes nothing and marks no state stale.

The target encoder's edit support decides which edits it can persist:

| Support | Formats | `--set` | `--config` |
| --- | --- | --- | --- |
| Verified history | CADIR, `solidcraft` | admitted | admitted |
| Evaluated geometry | `step`, `iges`, `rhino`, `xt`, `usd` | refused (`edit_requires_history`) | admitted when the switched configuration leaves no exported state stale |
| Unverified history | `f3d`, `sldprt`, `fcstd` | refused (`edit_target_unverified`) | refused (`edit_target_unverified`) |

A refused edit writes no CAD file. The write also refuses `export:edit.dropped`, `export:evaluation.stale`, and `export:edit.unverified`. The same rules apply to `convert` of a CADIR file whose content differs from the digest its decode sidecar records, such as the output of `edit -o FILE.cadir.json`: the target must keep the edit. `edit` prints one line per edited value and one line of its impact on standard error.

The report's `edit` object lists:

- `applied_edits`: per `--set`, the parameter id, `name`, `requested` value, `old_value` and `new_value`, and `changed`; for `--config`, the scope and the old and new configuration, each with its name, and `changed`.
- `recomputed_parameters`: the other parameters whose value changed, with `old_value` and `new_value`.
- `cleared_parameters`: the parameters whose value the edit cleared, with `old_value`.
- `removed_overrides`: the configuration and arrangement overrides that stated a value and no expression, which the edit removed.
- `affected_features`: the features whose states the edit invalidated, by `id` and `name`.
- `invalidated_states`: the current states and evaluations that are no longer current.

A value is `{ "value", "unit" }` in the canonical unit of its kind: millimetres, radians, kilograms, and seconds.

## Inspect, dump, and check

Inspect a container without decoding its model:

```sh
cadmpeg inspect bracket.f3d
cadmpeg inspect bracket.f3d --json
```

`inspect` uses `cadmpeg_registry::resolve_and_inspect_with` and refuses equal-confidence format candidates by name.

`inspect features FILE` lists native features under the scan budget. It reads the format's feature listing and writes the detected format, the scanned count, and one row per admitted feature (`ordinal`, `kind`, `suppressed`, `operands`). Operand state `unknown` means the listing did not resolve the operands. When the scan stops on a source, expansion, retention, time, feature-count, or nesting ceiling, or on a partial record, the command exits 0 and writes the admitted rows and the stop reason. A format with no feature scan, and a file whose format is not recognized, exit 2. The message names the detected format when detection selected one.

`query features` reads the decoded design. Its rows carry feature ids, names, the resolved operation, configuration suppression, and dependencies.

```sh
cadmpeg inspect features corpus/sldprt/cut_blind_default.SLDPRT
cadmpeg inspect features corpus/f3d/cylinder_primitive_prefixed_489.f3d --json
cadmpeg query features corpus/alibre/box.stp
```

`--input-format` (`--from`) selects the reader and skips detection. `--limits desktop|service` selects the input-admission profile (`desktop` is the default). `--max-input-bytes N` overrides that profile's physical input cap. The scan uses the `ScanLimits` ceilings. A smaller input cap also lowers the scan's source-byte ceiling.

Dump a native file to canonical CADIR JSON:

```sh
cadmpeg dump bracket.f3d -o bracket.cadir.json
```

Without `-o`, artifact-producing commands write the artifact to stdout and diagnostics to stderr.

Validate a CADIR or native file:

```sh
cadmpeg check bracket.cadir.json
cadmpeg check bracket.f3d --json
```

`check` runs a bounded measurement pass and reports four warning classes: non-traversal coedge rings (`ring_order`), reversed pcurve lists (`pcurve_order`), face sense vs. loop winding mismatches, and conflicting closed-body volumes (`orientation`). When the pass exhausts its work allowance (narrower under `--limits service`), it emits one `info` finding (`measurement_incomplete`) with unchecked counts. These findings leave the exit status unchanged ([measurement contract][measurement]).

Stored geometric validation properties (imported from STEP and preserved in CADIR) are checked against measured values. Discrepancies beyond numeric error plus model uncertainty emit a `declared_measure` error and fail the check; unresolved targets or unavailable quantities emit warnings.

`--container-only` stops native decoding before geometry and records a `scope` with `model`, `design`, and `process` set to `false`. `convert` still runs on such documents and charges an empty-output loss if the writer has nothing to emit.

## Reproduce a finding

`check --report` records `input_path`. `repro` reads one finding from that report and writes a fragment bundle to a new file:

```sh
cadmpeg check model.cadir.json --report report.json
cadmpeg repro --from report.json --finding 0 -o bundle.json
cadmpeg check --fragment bundle.json
```

`--shrink` reduces that fragment while its check still reproduces the finding signature. It stops when the time budget ends. The default budget is 10 seconds. `--shrink-budget SECS` sets the budget. The value is a finite number of seconds greater than 0, and the flag requires `--shrink`. The result is not guaranteed to be minimal. Shrinking does not make the fragment anonymous.

```sh
cadmpeg repro --from report.json --finding 0 -o bundle.json --shrink
cadmpeg repro --from report.json --finding 0 -o bundle.json --shrink --shrink-budget 30
cadmpeg repro --from report.json --finding 0 -o bundle.json --shrink --json
```

Standard output then reports the original and shrunk byte and record sizes, the reduction, whether the finding signature reproduced, and the budget. `--json` writes that summary as JSON. The fragment is still written to `-o`. An existing output file is left in place.

## Raw byte tools

`cadmpeg inspect` includes byte inspection subcommands that work on any file. Offsets and lengths accept decimal or `0x` hex with optional `_` separators.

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
cadmpeg inspect cmp-container corpus/f3d/compute_identical.f3d corpus/f3d/compute_optimized.f3d
```

Key options and aliases:

- `read`: `--endian le|be` (default `le`), `--count N` (`-n`), `--stride N` (`--step`, defaults to scalar width).
- `find`: `--encoding hex|ascii|utf16le` (`??` acts as a hex byte wildcard), `--max N` (`0` for unlimited), `--context N`.
- Common aliases: `--length` for `--len`, `--min-len` / `--min-length` for `--min`, `--start` for `--offset`, `--input FILE` for single-file inputs. `cadmpeg inspect bytes <tool>` is equivalent to `cadmpeg inspect <tool>`.
- Pass `./hex` (or another relative path) if a filename collides with a subcommand name.

`--layout` takes a comma-separated field list with no implicit alignment:

| Field | Meaning |
| --- | --- |
| `u8`, `i8` | One byte (no endianness suffix). |
| `u16le`, `i32be`, `f64le`, ... | Multi-byte scalar (`le` or `be` required). |
| `bytesN` | `N` raw bytes printed in hex. |
| `padN` | `N` skipped bytes (unnamed). |

Any field except `padN` accepts `:name`; unnamed fields default to `f<index>`. `struct --count N` fails with an error if the run passes end of file.

`inspect container` lists ZIP (`header/data/packed/unpacked/method/crc32/name`) and CFB (`id/kind/size/alloc/path`) members, single-quoting names so brackets in `.f3d` paths remain safe in shells. `inspect extract FILE MEMBER` writes one decompressed, CRC-checked ZIP entry or CFB stream to `-o FILE` or stdout using exact member-name matching. Other container formats are listed by `cadmpeg inspect FILE`.

`inspect cmp` performs positional byte comparison, reporting the first differing offset, total differing bytes, and differing spans (`--gap` merges nearby spans). It exits `1` on any byte or length difference.

`inspect cmp-container A B` compares decompressed members of two ZIP files or two CFB files. Members are ZIP entries, CFB streams, and non-root CFB storages, matched by exact name. A storage has no bytes. The root storage is not a member. Stored and deflated copies of the same bytes match. Entry order, ZIP timestamps, header offsets, and CFB sector layout do not affect the result. `--gap N` joins differing spans separated by at most N equal bytes (default 8). `--max-runs N` prints at most N spans for each changed member (`0` prints every span). The text reports unchanged, changed, added, and removed counts and lists only the members that differ. `--json` prints the versioned `inspect` report. `cadmpeg query summary -` reads that report. Exit status `0` means the member names, kinds, and bytes match. Exit status `1` means a member was added, removed, or changed. Exit status `2` means an operational error. A ZIP file and a CFB file cannot be compared.

## Compare models

`diff` compares two decoded models structurally (units, tolerances, arena membership, and entity fields) and exits `1` when they differ:

```sh
cadmpeg diff before.cadir.json after.cadir.json
cadmpeg diff before.f3d after.f3d --json
```

`diff --geometry` measures all bodies in model space and matches them without entity IDs:

```sh
cadmpeg convert part.step -o part_rt.step --to step:ap242-e3
cadmpeg diff part.step part_rt.step --geometry
cadmpeg diff part.step part_rt.step --geometry --tsv
```

Area, volume, centroid, bounding box, shell closure, and orientation compare within combined value errors and a relative floor (`--geometry-tolerance REL`, default `1e-9`). Verdicts are `agree`, `disagree`, or `inconclusive` (`disagree` and `inconclusive` exit `1`). `--tsv` prints one row per value; `--json` attaches a `geometry` section. Bodies that no geometric match pairs then pair by signature (kind, counts and faces per surface kind); the text marks such a pair `(signature)`, the TSV adds a `signature_pair` row, and the JSON pair has `pairing` `signature`. A paired body whose face the tessellator refuses or whose refinement stops early is named in the text and in `geometry.surface_diagnostics`, with the face ID and the reason. The cause remains `compare.surface-unverified`. Matching runs within a pair allowance scaled by `--limits`. See [docs/measurement.md][measurement].

`diff --design` compares resolved parameters and features without entity IDs. Each side resolves as `query params` and `query features` do: each scope's active configuration, else its base with its active arrangements in force. The decode reads design depth. An input whose recorded scope excludes design is refused (`insufficient_depth`, exit `1`), and the refusal names that input. One scope on each side matches regardless of its label. Several scopes match only when every product-definition label is unique and the two label sets are equal. Reported names are then `scope::name`. A parameter matches by the name that selects it in `edit --set` and `query dependents --parameter`: its name where the scope holds that name once, else `owner.name` where that is unique. A feature matches by a name its timeline holds once. A parameter or feature with no such name matches the record of the other side with the same id. A record that still has no partner makes correspondence `inconclusive`. A match compares the resolved value, the parameter kind, the operation family, and the suppression state. An unknown suppression agrees with any. Values print in the parameter's unit, as `query params` prints them. Two parameters with no cached value agree when their expression text is equal and non-empty, or when both expressions are empty and the definitions are equal. Different expressions with no cached value are `inconclusive` (`design.uncached-parameter`). Expression text that differs while both resolved values are present and equal is a note and does not change the verdict. A change of feature order is `inconclusive` (`design.feature-order`). A parametric feature tree against a tree that is only import, stored, or native is `disagree`, including when a feature has no name. The verdict is `agree`, `disagree`, or `inconclusive`. Each `inconclusive_reasons` entry has a `code`, the `subjects` it names, and a `next_step`. Exit status `0` means `agree`. Exit status `1` means `disagree` or `inconclusive`. An `agree` verdict matches the resolved projection. It does not prove that a parameter edit rebuilds both files the same way. Verify that with an edit and a rebuild.

```sh
cadmpeg diff A B --design
cadmpeg diff A B --design --json
```

`diff A B --geometry --design` runs both comparisons. The combined verdict is `agree` only when both agree, `disagree` when either disagrees, and `inconclusive` otherwise. Exit status follows that verdict. The text prints a `geometry verdict` line, a `design verdict` line, and the combined `verdict` line last. `--json` and `--report FILE` add a `design` object. The JSON report always has a top-level `verdict`; a structural `diff` gives `agree` where the documents do not differ. `different` is `true` only for `disagree`. `--tsv` stays the geometry table and conflicts with `--design`.

Structural `diff` uses entity IDs and arena fields. `--geometry` compares measured bodies. `--design` compares the resolved design projection. An edit and a rebuild are still required to show that both files behave the same way.

## Measure models

`measure` computes geometric properties in model space (or occurrence space):

```sh
cadmpeg measure part.step
cadmpeg measure part.step --faces --kind cylinder --tsv
cadmpeg measure part.step --face face#46 --json
cadmpeg measure part.step --mesh --chord 0.01 --angle 0.25
```

Selection and filtering:

- Default (no entity selector): one row per body plus document totals.
- `--face ID`, `--edge ID`, `--faces`, `--edges`, `--surface ID` (carrier parameters and referencing faces/bodies).
- `--body ID` narrows the scope; `--kind KIND[,KIND...]` and `--radius RANGE` (`MIN..MAX`, `MIN..`, `..MAX`, or `R`) filter face rows. IDs accept exact strings or unique suffixes.
- `--occurrence ID` measures a prototype subtree in assembly occurrence space. Repeat `--occurrence` outermost-first when a subassembly appears multiple times (`--occurrence SUB --occurrence PART`). Unplaceable spaces omit rows and report unavailable totals with a reason.
- `--instances` enumerates every active, non-suppressed instance from the root definitions (plus root-owned and unlisted bodies), places each body by its occurrence chain and own transform, emits one row per placed instance, and totals area, closed volume, and bounding box across all instances. Mutually exclusive with `--occurrence`.
- `--evaluation ID` measures a stored evaluation (exact id or unique id suffix). `--config CONFIG` measures that configuration (exact id, unique name, or unique id suffix). `--scope SCOPE` selects the product definition when more than one scope matches `CONFIG`. `--evaluation` and `--config` conflict. These options, and `--reject-stale`, load at design depth. The default measure loads at geometry depth.

Face rows report carrier kind and parameters, trimmed area, boundary and seam lengths, bounding box, loop roles, and orientation. Body rows report area, closed volume, centroid, second moments of volume about the centroid (mm^5) with principal moments and axes, and with `--density VALUE` (kg/m^3), mass (kg) and inertia tensor about the centroid (kg*mm^2). Every value includes unit, method, numeric error, and model uncertainty, or an unavailable reason code ([measurement contract][measurement]).

`--tsv` prints a single unit-labeled table (`space` and `occurrence` columns; `carrier_placement` on surfaces) and accepts at most one of `--faces`, `--edges`, or `--surfaces`. `--json` writes the versioned envelope to stdout; `--report FILE` (`-o`, `--output`) writes it to a file. `--limits service` applies a smaller work allowance. Documents without model geometry charge `measure:output.empty`, which `--reject-empty` refuses with `strict_measure_rejected`.

With `--evaluation` or `--config`, text output prints `state: {kind} {id} ({status})` and JSON adds `measure.state` (`kind`, `id`, `scope`, `status`). TSV keeps its columns. `status` is `current`, `stale`, `failed`, or `none`. A status other than `current` writes a warning to standard error and exits 0. `--reject-stale` exits 1 with `stale_state_rejected`. Passed alone, `--reject-stale` exits 1 when any current state is not `current`.

`--mesh` tessellates every body in scope and writes `measure.mesh`. `--chord FLOAT` is the chord deviation in model length units (default `0.01`). `--angle FLOAT` is the angular tolerance in radians (default `0.25`). Both require `--mesh`. Each value is finite and greater than 0; any other value exits `2`. Each face row has `body`, `face`, `status` (`meshed`, `exhausted`, or `refused`), `triangles`, `vertices`, `max_boundary_deviation` when the face has a mesh, and `reason` when the tessellator refuses the face or stops refinement early. `mesh.summary` counts faces, the three statuses, triangles, and vertices. `mesh.chord` and `mesh.angle` record the tolerances; `angle` is in radians. `--body`, `--occurrence`, and `--instances` limit the bodies. A face, edge, or surface selector leaves those bodies in the mesh. The command exits `0` when a face is refused. `--tsv` prints the measure table. The mesh section is in the text output and in the JSON report.

## Inputs and outputs

Built-in decoders detect formats by content, covering `.f3d`/`.f3z`, `.FCStd`, `.ipt`/`.iam`, `.sldprt`/`.sldasm`, `.3dm`, `.CATPart`, IGES, STEP, bare ASM/ACIS (`.sat`/`.smt`/`.smb`/`.sab`), NX `.prt`, Creo `.prt`, Creo View `.pvz`, SolidWorks eDrawings `.eprt`/`.easm`, Alibre `.AD_PRT`/`.AD_SMP`, Solid Edge `.par`/`.psm`/`.asm`, IronCAD `.ics`, Onshape bundles, OpenUSD (`.usda`/`.usdc`/`.usdz`), and CADIR JSON. Pass `--input-format` (`--from`) to bypass detection. Single-file commands accept `--input FILE` as an alias for the positional argument; two-file commands (`diff`, `inspect cmp`, `inspect cmp-container`, `inspect extract`) take positional arguments only.

Output formats:

- `cadir` (alias `json`): canonical CADIR JSON.
- `step`, `iges`, `usd`: ISO 10303-21 Part 21, IGES Fixed ASCII, OpenUSD layers/packages.
- `fcstd`, `f3d`, `rhino`, `sldprt`: native writers for their supported subsets.

Run `cadmpeg formats` to list the readers and writers compiled into this binary. Run `cadmpeg dialects [FORMAT]` to list dialect IDs and their declared read and write dispositions.

`cadmpeg formats --json` and `cadmpeg dialects [FORMAT] --json` write a versioned command report. `query summary` reads that report. Each format row records `compiled_reader`, `compiled_writer`, `edit_support`, the write dialects compiled into this binary, and `declared_dialect_count`. `edit_support` is `verified_history`, `unverified_history`, or `evaluated_only` when this binary has a writer, and null when it does not. A format that the registry declares and this binary does not compile has `compiled_reader` and `compiled_writer` set to false. `dialects --json` lists each declared dialect with `declared_read`, `declared_write`, and `compiled_write_target`.

Each output file is written atomically. Multi-file writers (such as SolidWorks) write the root to `-o FILE` and additional definitions to `<stem>-<n>.<ext>` alongside it; they refuse stdout and write files individually. Existing outputs and input files are preserved unless `--force` is passed. An explicit `--to` overrides a conflicting output extension with a warning.

## Reports and contract

Pass `--report FILE` to `dump`, `convert`, or `edit` to save a versioned JSON report covering decode, check, and export stages. `--report -` writes that report to standard output when the CAD output does not go there. Pass `-o FILE`, or `--dry-run` on `convert` or `edit`. When the CAD output goes to standard output, `--report -` exits `2`.

```sh
cadmpeg convert bracket.f3d -o bracket.step \
  --report bracket.conversion.json
cadmpeg dump bracket.f3d -o bracket.cadir.json --report -
```

A dry-run report of `convert` or `edit` sets `dry_run` to `true` and lists `planned_outputs`, the decode sidecar of a CADIR output included. `export` is the planned export report. No CAD file or decode sidecar is written. A report of a real run lists `written_outputs`: each file's `path`, `kind` (`cad` or `decode_sidecar`), and, for a CAD file, `sha256` and `entities`.

`status` is `ok` (exit `0`), `refused` (exit `1`), or `failed` (exit `2`). A `failed` report of a typed failure, such as `decode_failed`, `encode_failed`, or `resource_limit`, holds the `refusal` object. `dump`, `convert`, and `edit` also write a `failed` report for any other failure, with `error` set to its message, except when the report destination itself is refused.

`inspect`, `check`, `diff`, and `measure` produce no separate artifact and accept `--json` (stdout) or `-o`/`--output` (file). `--report -` is refused on those commands because standard output already receives their result.

When loading CADIR JSON with a matching decode sidecar, `read_report` holds the current read's losses and `decode_report` holds the original decode report; stale sidecars populate `sidecar_stale`. In `diff` reports, per-input reports appear in `inputs` in argument order.

Report guarantees:

- Every report carries `ir_version`. Within a version, releases only add fields or enum values; consumers ignore unknown keys.
- Unreached stages are `null` or absent. Refused runs may contain only the header, `status`, and `refusal`.
- `message` and `notes` are human-readable and may change between releases.
- `check --report FILE` includes `input_path`; `check --json` omits it.
- `query` accepts reports matching its own `ir_version`.

## Query reports and CADIR

`query` projects views from command reports, CADIR documents, or `<stem>.fidelity.json` sidecars without `jq`. Aggregate views and `group` output TSV with headers; `item`, `graph`, and `join` output JSON. Pass `-` to read stdin, or `--json` for the versioned JSON envelope.

`summary`, `counts`, `item`, `group`, `graph`, `join`, `schema file`, `params`, `features`, `history`, `assembly`, and `dependents` also accept a native CAD file and decode it at design depth. `--input-format` (`--from`) forces the format. `--limits` selects `desktop` or `service`. `--max-input-bytes` overrides that profile's input cap for a native decode. Native format detection runs first. An unrecognized JSON object is read as a CADIR document, a command report, or a decode sidecar, and a leading UTF-8 BOM on that object is ignored. `coverage`, `findings`, `losses`, and `fidelity` read a command report or a decode sidecar. `lowering` reads `export.lowering` from a `convert` or `edit` command report, including a dry-run report, and refuses a native CAD file. `join --right-file` accepts a second document; `--input-format-right` (`--from-right`) forces that file's format.

```sh
cadmpeg query counts corpus/alibre/box.stp
cadmpeg query summary corpus/alibre/box.stp --from step
```

```sh
cadmpeg check bracket.f3d -o report.json
cadmpeg query findings report.json
cadmpeg query losses report.json
cadmpeg query coverage report.json
cadmpeg convert bracket.f3d --to FORMAT --dry-run --report - | cadmpeg query lowering -
cadmpeg query lowering bracket.conversion.json --json
cadmpeg query counts bracket.cadir.json
cadmpeg query item bracket.cadir.json geometry.faces FACE_ID
cadmpeg query item corpus/alibre/box.stp geometry.faces --where sense=forward --head 5
cadmpeg query group corpus/alibre/box.stp geometry.coedges --by sense
cadmpeg query group corpus/alibre/box.stp geometry.faces --by sense --where sense=forward --json
cadmpeg query schema types design.features
cadmpeg query schema --raw
cadmpeg query schema sidecar --raw
cadmpeg query schema file part.cadir.json native.nx.class_definitions
cadmpeg formats --json
cadmpeg dialects step --json | cadmpeg query summary -
cadmpeg query graph bracket.cadir.json design.features ID --hops 1
cadmpeg query graph bracket.cadir.json geometry.bodies ID --reverse --hops 3
cadmpeg query join bracket.cadir.json model.occurrences model.product_definitions \
  --left-key prototype --right-key id
cadmpeg query summary report.json
cadmpeg query summary part.measure.json
cadmpeg query fidelity part.cadir.fidelity.json
cadmpeg query fidelity part.cadir.fidelity.json --stream S -o s.bin
cadmpeg query params bracket.cadir.json
cadmpeg query params bracket.cadir.json --scope SCOPE --config CONFIG
cadmpeg query features corpus/alibre/box.stp
cadmpeg query history bracket.cadir.json
cadmpeg query assembly bracket.cadir.json
cadmpeg query assembly bracket.cadir.json --bom
cadmpeg query dependents bracket.cadir.json --parameter NAME
cadmpeg query dependents bracket.cadir.json --feature NAME --upstream
```

Subcommand behavior:

- `counts` (alias `arenas`): lists arena sizes across `geometry`, `model`, `design`, `process`, and `native.<codec>`, or `entity_counts` on a check report.
- `item` (alias `record`): looks up records by exact ID or unique suffix across `<home>.<arena>` or `native.<codec>.<arena>` (bare arena names resolve to their home). Omits ID to print the first record (`--head N` for the first `N`). `--where PATH=VALUE` keeps records whose field equals VALUE and applies before `--head`. Repeat `--where` to require every predicate. `null`, `true`, `false`, and a finite JSON number are typed (`1` matches `1.0`). Any other unquoted text is a string. A double-quoted value is a JSON string (`"true"`, `"null"`, `"42"`, `""`). A missing field matches nothing, including `null`. An ID that exists and fails `--where` is omitted with an error that names the record. `--fields a,b.c` projects TSV columns.
- `group`: counts records in one arena by the scalar at `--by PATH`. TSV columns are `value`, `kind`, and `count`. Kinds are `string`, `number`, `bool`, `null`, `missing`, `array`, and `object`. `1` and `1.0` share a number group. A missing field is `<missing>`. JSON `null` is `null`. An array is `<array>`. An object is `<object>`. Those four stay distinct from strings with the same spelling. Rows sort by count descending, then by kind, then by value text. A tab, newline, or carriage return in a value becomes a space. `--where` uses the same predicates as `item`. An empty match prints the header only. `--json` reports `total_records`, `matched_records`, and `groups` (`value`, `kind`, `present`, `count`). `present` is false only for a missing field.
- `graph`: walks ID references starting from selected records. Options: `--hops N` (default `1`; `0` prints starts only), `--follow PATH,...`, `--reverse` (incoming edges), `--max-paths` (default `10000`, truncates with a stderr note and exits `0`).
- `join`: matches two arenas on `--left-key` and `--right-key` (`matched`, `unmatched`, or `all`). `--right-file` joins across two documents.
- `schema`: `schema` and `schema types [ARENA]` print compile-time neutral IR types and tagged-union variants. `schema sidecar` prints the decode sidecar shape. `schema file FILE [ARENA]` infers field paths, JSON types, sample values, and `relation` (`id`, `ref`, `refs`) from a file. `--json` prints that projection in the versioned command report. `--raw` prints the compiled JSON Schema document for `schema`, `schema types`, and `schema sidecar`, with no report envelope. `--raw` conflicts with `--json`. An arena name and `schema file` refuse `--raw`. Unknown arena names list available arenas.
- `fidelity`: lists retained source records in a decode sidecar. `--stream NAME -o FILE` reassembles that stream byte-exactly and refuses gapped or extent-only records.
- `lowering`: lists each source feature as `editable`, `frozen`, or `omitted`, then each freeze boundary when the report has any. `source_operation` is the operation wire name (`extrude`, `sketch`, `native`, `stored`). `--json` returns counts, the feature rows, and the freeze boundaries.
- `params`: one row per parameter, grouped by owner in timeline order. `--scope` and `--config` select by exact id, name (a definition's label, else its source name), or unique id suffix. Each scope resolves its active configuration, else its base with its active arrangements in force. `owner` names the feature, container, or attribute that holds the parameter. `value` is in `unit` with twelve significant digits. `driver` is `expression`, `driven`, `assigned`, or `unset`. `overridden` is `yes` when a configuration in force or an arrangement in force states the parameter.
- `features`: timeline order of the decoded design. A feature that no container places is omitted. `suppressed` is `yes`, `no`, or `unknown` where no level states it. `status` is the status of the stored state after the feature, from an evaluation or the scope's current state: `current`, `stale`, `failed`, `stateless`, or `none`. `inspect features` lists the native feature table under the scan budget and can stop with a partial census.
- `history`: scope order, then timeline position. `kind` is `current_state` or `evaluation`. `name` is the feature the position follows. `bodies` counts the bodies of the resolved state, and is empty where the evaluation stores no content or its base chain does not resolve. `base_depth` is the length of an evaluation's base chain, `0` for a current state or an evaluation with no content, and empty on a cycle or a missing evaluation.
- `assembly`: the walk starts at each root product definition, or at the definition `--scope` names. `--config` resolves one configuration and applies to occurrences whose owner scope holds it. `path` joins occurrence ids with ` > ` in TSV and is an array in JSON. `suppressed` and `visible` are `unknown` where no record states them. `transform_kind` is `identity`, `rigid`, `similarity`, or `affine`, within single-precision tolerance. `--bom` prints `count` and `active_count` per prototype; `active_count` counts instances not known to be suppressed.
- `dependents`: `--parameter` or `--feature` names the seed. Exactly one is required. `--upstream` lists what the seed reads, without the seed's own output state. The default lists what reads the seed: the evaluations and current states that an edit of the seed makes stale. `--scope` limits the seed and every row to one product definition. `query graph` walks raw JSON ID fields. `query dependents` resolves canonical expression `$i` and `@i` references, `StateRead` anchors, timeline order, owned sketch and sheet rollup, and configuration and occurrence overrides.

In the `params`, `features`, `history`, `assembly`, and `dependents` views, a JSON flag is a Boolean, a count or a value is a number, and an absent or unknown value is `null`. TSV prints `yes`, `no`, or `unknown` for a flag and an empty cell for an absent value. Empty or unreached sections print the header, log a note to stderr, and exit `0`. An empty lowering table does this. A report with no export section exits `2`. An export that omits `lowering` exits `2` and names the target writer when the report states one. Views incompatible with the input artifact exit `2` and name the command that produces the required artifact.

## Exit status

- `0`: operation completed (positive verdict on verdict commands).
- `1`: negative verdict or semantic refusal. Verdict commands are `convert` (refused write), `edit` (refused edit or refused write: `edit_rejected`, `edit_requires_history`, `edit_target_unverified`, `strict_export_rejected`), `check` (failed check), `diff` (models differ, or `insufficient_depth` for `--geometry` on a container-depth input), `inspect cmp` (files differ), and `inspect cmp-container` (container members differ). `dump` and `measure` exit `1` on `strict_decode_rejected` (`--no-salvage`) or `unsupported_dialect`; `measure` also exits `1` on `strict_measure_rejected` (`--reject-empty`) or `stale_state_rejected` (`--reject-stale`).
- `2`: operational error (bad arguments, unrecognized input, decode/encode failure, I/O error).

`dump`, `query`, `measure`, and `inspect` (except `inspect cmp` and `inspect cmp-container`) are non-verdict commands. In `measure`, an unavailable quantity is data and leaves the exit status `0`.

Run `cadmpeg help <command>` for full command options.

## Documentation

- [Format support][support]
- [Architecture][architecture]
- [Contributing][contributing]
- [Clean-room and legal policy][legal]
- [Repository][repo]

Requires Rust 1.88 or later. Licensed under Apache-2.0.

[architecture]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/architecture.md
[contributing]: https://github.com/cadmpeg/cadmpeg/blob/main/CONTRIBUTING.md
[legal]: https://github.com/cadmpeg/cadmpeg/blob/main/LEGAL.md
[measurement]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/measurement.md
[repo]: https://github.com/cadmpeg/cadmpeg
[support]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md
