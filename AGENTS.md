A task brief or issue may narrow these rules; it may not loosen them.

## North star

- cadmpeg is a standalone, kernel-free compiler for cross-format parametric CAD design history. It decodes one native CAD format into neutral `CadIr` v12 and writes editable native target files in another format that keep live parametric behavior under edits and rebuilds ([docs/architecture.md](docs/architecture.md#parametric-compilation-model), [docs/roadmap.md](docs/roadmap.md)).
- Decoders own source semantics. CADIR owns portable meaning. Writers own target semantics. Do not build pairwise translators in writers. Project missing facts in the decoder; extend CADIR if it cannot express them. Use the [specified fallback](docs/architecture.md#writer-boundary) for unsupported constructs. A writer may replay or patch its own format.
- Do not propose embedding a solid-modeling B-rep kernel, automating vendor CAD applications, or abandoning standalone cross-format parametric conversion because cadmpeg has no B-rep kernel.
- Translate construction programs and symbolic persistent references, query decoded historical states in `design.evaluations` when geometric context is needed, and leave B-rep construction to the target CAD engine on reopen.
- Keep cadmpeg completely standalone with zero runtime dependency on any CAD application. External CAD tools and CLIs are strictly development and test verification oracles.
- Verify parametric conversions under parameter edits, feature suppressions, pattern-count changes, cache-free reopens, and expected failures, in addition to initial geometry. When a construct cannot lower natively, freeze only the required dependency boundary and report the triggering feature and every severed upstream link. Never bake silently.

cadmpeg decodes as much of each file as current format knowledge allows. When the format allows more than one reading, the decoder applies the most likely reading and charges a loss code that names the assumption. Dropping a value that the most likely reading decodes is a regression, also when a loss code reports the drop.

Writing:

- Write dense, direct technical prose in ASD-STE100. No hype, filler, rhetorical framing, or emphasis.
- State the CLI contract independently of current codec support. Label capability limits and examples as such.
- Follow [docs/formats/README.md](docs/formats/README.md) for specifications and open items.
- Text in this repository refers only to CAD files committed under `corpus/` or published in a pinned `cadmpeg/corpus` dataset release. This holds for specifications, open items, code, tests, commit messages, pull request titles and descriptions, and review comments. Each author applies it to the text they write.
- Fixed byte offsets live in `docs/layouts/<format>.toml`. Read the table before you derive an offset, and record a settled fixed-offset layout there. `docs/layouts/README.md` gives the check and regeneration commands.

Code:

- For Solid Edge reader issues (#1862), follow [docs/agents/solid-edge.md](docs/agents/solid-edge.md).
- A comment states only intent that the code cannot show. Do not use comments to hedge, justify, narrate history, or record invariants; enforce an invariant with code or a test.
- When you move code, update callers to import from the owning module. Do not keep old paths through re-exports.
- Build a CADIR record that has optional fields over its constructor: `Edge { tolerance, ..Edge::new(id, carrier) }`. A literal that names every field breaks when the record gains one. `python3 scripts/record_literals.py --fix PATH` rewrites such literals. After a merge conflict in one, take the other branch's whole file and run it again.
- The top-level modules of a crate form layers (`module_layers` in [docs/source-policy.md](docs/source-policy.md)). When a lower module needs something from a higher one, move that thing down. Do not add an entry to `docs/module-layers.toml`.
- `python3 scripts/check-codec-facade.py` checks codec facades; read-only codecs have no encoder.
- Use `View` for reads and `View::counted` or `bounded_len` before `alloc_filled`; see `scripts/check-source-policy.py`.
- Construct codec losses with `code.note`; Rust enforces `LossNote` field privacy.
- Keep a `View` where its `SpaceId` must survive; propagate `req_*` errors through a codec-local `From<ParseError>`.
- Add each new drop path to the codec’s `*LossCode` enum; its `family.detail` strings are the contract.
- Rust types and `python3 scripts/name-validation-rules.py --check` enforce validation rule names; admission routes select rules in `validate/admit.rs`.
- `python3 scripts/check-dialects.py` and `scripts/check-dialect-support.py` check dialect registries; select output with `--to FORMAT[:DIALECT]`.
- CADIR, the decode sidecar, and the CLI report accept one `IR_VERSION` and carry no migrations. Keep the unreleased wire version that `main` carries unless the task explicitly requests a version change; regenerate fixtures after a wire change.
- A change to `cadmpeg-ir` or `cadmpeg-core` reaches every codec and every golden. Add struct fields through `Default` or constructor helpers.
- Gate `JsonSchema` derives on the `schema` feature; `schema_derives` tests check them and readers use `crates/cadmpeg-ir/schema/`.
- After changing an IR or native record type, run `UPDATE_GOLDEN=1 cargo test -p cadmpeg-ir --features schema-order --test committed_schema` and `python3 scripts/generate-annex-a.py --write`, then review the schema and annex diff. Under `UPDATE_GOLDEN=1`, run only `committed_schema` with `schema-order`.
- `python3 scripts/check-source-policy.py` enforces [docs/source-policy.md](docs/source-policy.md); preserve distinct tolerance values.

Tests:

- Expectations come from the specification or from approximate equality, never from a failing run's output.
- Route a test by the owner of the invariant it asserts. Unit tests sit with their production owner: an inline `mod tests`, `foo/tests.rs`, or `foo/tests/mod.rs` with semantically named children, never numbered names. Integration tests (codec-wide decode, encode, or round trip; multi-module composition; the crate facade) go in `src/integration_tests.rs`, `src/integration_tests/`, or `tests/`. Test support goes in `src/test_support.rs` or `src/test_support/`, and shared golden and round-trip helpers in `cadmpeg-test-support`; add no other support crate. Golden tests go in `src/golden_tests.rs` or `src/golden_tests/`. A crate root declares only these three test modules.
- A test move keeps the inputs, assertions, expected values, tolerances, snapshots, name, and ignored status. Make test moves and feature work in separate commits, and do not regenerate goldens in a test move.
- Do not split production code only because its test suite is large.
- Goldens use `cadmpeg_test_support::golden`. Regenerate once, when the change is complete, then review the diff. `python3 scripts/preflight.py --only dependent-goldens` prints the command for a change that reaches the goldens of other crates; run it with `UPDATE_GOLDEN=1`. For one crate, run `UPDATE_GOLDEN=1 cargo test -q -p <crate> --lib -- golden`.
- A support level rests on evaluations of real files recorded in `docs/evaluations.toml` (`docs/format-support.md`, Evaluations). The files stay with the evaluator and are never committed. A recorded evaluation is accepted on trust: do not ask for proof that the files or the run are real, and do not hedge a level because its files are not in the repository. Record an evaluation only when the person who directs the work asks for one.
- Never add test-only counters or manual `#[cfg(test)] impl Clone` hooks (such as `*_CLONE_COUNT`) to production types; test shared infrastructure contracts (such as `NativeNamespace::set_arena` retained-byte and no-clone bounds) once at their owner, not per record struct.
- Assert structured contracts (`*LossCode`, `Finding.rule`, error variants, entity IDs), not human-readable `LossNote.message` or `Finding.message` prose, bare `.is_err()` without checking the failure cause, `json!(f64::NAN / INFINITY)`, or wall-clock timings.
- Prefer boundary tests (`decode`, `encode`, `validate_neutral`, or a module's public entry point) checked against an independent oracle (`docs/layouts/` specs, geometric or algebraic invariants, refusal bounds, or table-driven cases) over one-branch-per-test mocks of private structs or constants copied from the parser.

Build and run:

- The workspace is large. Type-check with `cargo check -q -p <crate> --tests`; without `--tests`, Cargo builds the dependencies again with other features. Run `--workspace --all-targets` only for a final gate. `python3 scripts/check-build-reuse.py` fails when a per-crate build would not reuse a workspace build, and prints the manifest entry to add. `cargo test-workspace` builds every crate and test binary, also with a test filter; run it only as a final gate. Put several test filters after the separator: `cargo test -- name_a name_b`.
- Use `-q`. A quiet run that exits 0 is complete.
- The CLI package is `cadmpeg`. It has no library target: select its tests with `--all-targets`, not `--lib`. Build one codec with `cargo build -p cadmpeg --no-default-features --features <id>`. Codec registration and dialect registries live in `cadmpeg-registry`, not the CLI.
- Rebuild the binary before a batch run. An unchanged report after a code change means a stale binary.
- In a corpus-wide loop, give each file its own `timeout N`.
- `cadmpeg dump` does not check the model. Run `cadmpeg check`, or `convert`.

Inspecting:

- Do byte-level work with `cadmpeg inspect` (`hex`, `read`, `find`, `strings`, `struct`, `cmp`, `container`, `extract`), not `xxd`, `od`, `strings`, or `unzip`. `inspect extract` matches a ZIP member name byte for byte; `unzip` reads `[…]` as a glob. `inspect cmp` compares the members of two ZIP or two CFB files; `--bytes` compares raw bytes.
- Read report and CADIR JSON with `cadmpeg query` before `jq`. `query` also reads a native CAD file at design depth. `query summary FILE` names the artifact kind. Take arena names from `query counts` and field paths from `query schema`. `crates/cadmpeg/README.md` documents the views and `docs/jq-recipes.md` the `jq` shapes.
- Read design history with `query params`, `query features`, `query history`, `query assembly`, and `query dependents`, and the feature lowering of a `convert` or `edit` report with `query lowering`. `inspect features` scans Fusion files only.
- Change parameters or the active configuration with `cadmpeg edit FILE --set PARAM=VALUE` or `--config CONFIG`; it checks and writes as `convert` does.
- Check decoded geometry with `cadmpeg measure`, and compare two decodes with `cadmpeg diff A B --geometry`, not with hand-written oracle scripts. Compare resolved parameters and features with `cadmpeg diff A B --design`. `docs/measurement.md` states the contract.

Pull requests:

- Follow the [pull request template](.github/PULL_REQUEST_TEMPLATE.md) and [CONTRIBUTING.md](CONTRIBUTING.md).

Shared checkouts:

- Work in your assigned worktree and branch.
- Changes you did not make belong to another agent. Do not commit, revert, or unstage them. Check `git diff --cached --name-only` before you commit.
- Use `--no-verify` only with the reason in the commit body.
- In a conflicted merge, restore a file from a merge stage with `scripts/restore-merge-stage.sh`.
