# jq recipes for CADIR documents

Prefer `cadmpeg query` before dropping down to `jq`; see the [CLI README](../crates/cadmpeg/README.md) for full usage details. `query` reads native CAD files as well as JSON artifacts. It decodes a native file at design depth, so no `dump` comes first. The CLI README names the inputs each view accepts.

| Subcommand | Purpose | Notes |
| --- | --- | --- |
| `query summary FILE` | Identifies the artifact kind | Summarizes a document, report, or sidecar. |
| `query counts FILE` | Lists present arenas | Reports entity counts per arena. |
| `query item FILE ARENA [ID...] [--where PATH=VALUE ...] [--head N] [--fields a,b.c]` | Fetches records or projects TSV columns | `--where` uses typed equality, returns every match, and runs before `--head`; missing fields match nothing, including `null`. A path that reaches no value in any record exits 2 and lists the fields. |
| `query group FILE ARENA --by PATH [--where PATH=VALUE ...]` | Counts records by the value at `PATH` | Supports `--where` filtering. |
| `query schema file FILE ARENA` | Prints inferred paths | Marks `--follow` paths and join keys with `relation=ref\|refs`. |
| `query graph FILE ARENA [ID...] [--hops N] [--follow PATH,...] [--reverse]` | Traverses ID references | Walks forward or reverse across arenas. |
| `query join FILE LEFT RIGHT --left-key PATH --right-key PATH` | Joins two arenas | Matches records on `PATH` keys. |
| `query params FILE [--scope ID] [--config ID]` | Lists resolved parameters | Values in their unit, grouped by owner; `--json` rows carry numbers, Booleans, and `null`. |
| `query features FILE [--scope ID] [--config ID]` | Lists timeline features | `suppressed` and the `status` of the state after each feature. |
| `query history FILE [--scope ID] [--config ID]` | Lists current states and stored evaluations | `kind` is `current_state` or `evaluation`. |
| `query assembly FILE [--scope ID] [--config ID] [--bom]` | Lists occurrence paths or a bill of materials | `path` is ` > `-joined in TSV and an array in JSON. |
| `query dependents FILE --parameter ID \| --feature ID [--scope ID] [--upstream]` | Lists what reads a seed, or what it reads | Resolves expressions, state reads, and overrides; `query graph` walks raw ID fields only. |
| `query lowering REPORT` | Lists feature outcomes from a `convert` or `edit` report | `--freeze-boundaries` shows triggers and severed links. `--json` sets `payload.reported` to `false` if the export has no lowering data. |

Other commands that replace `jq` work:

| Command | Purpose |
| --- | --- |
| `cadmpeg edit FILE --set PARAM=VALUE -o OUT` | Changes a parameter, or the active configuration with `--config`. Check the target's `EDIT` column in `cadmpeg formats`. |
| `cadmpeg diff A B --design` | Compares resolved parameters and features without entity IDs. |
| `cadmpeg inspect features FILE` | Scans native feature kinds when the reader supports it (currently Fusion only). Use `query features` for the decoded timeline. |
| `cadmpeg inspect cmp A B` | Compares the members of two ZIP or two CFB files, or raw bytes with `--bytes`. |

Use `jq` for comparisons other than equality and for aggregations that `query group` does not cover.

## Common `cadmpeg query` commands

Join occurrence `prototype` to its product definition:

```sh
cadmpeg query join doc.json model.occurrences model.product_definitions \
  --left-key prototype --right-key id
```

Follow a feature's `component` reference:

```sh
cadmpeg query graph doc.json design.features ID \
  --follow component --hops 1
```

Walk B-rep children (`region.body`, `shell.region`, `face.shell`) in reverse:

```sh
cadmpeg query graph doc.json geometry.bodies BODY_ID --reverse --hops 3
```

Find incoming references to a face:

```sh
cadmpeg query graph doc.json geometry.faces FACE_ID --reverse --hops 1
```

## jq ground rules

- Optional fields are omitted when unset, whereas lists, maps, and sets are always present (even when empty). Guard optional fields with `(.name // "")` or `(.ends.start // empty)`.
- `|` binds looser than `,`. Parenthesize piped expressions inside arrays or objects: `[(.faces | length), (.edges | length)]`.
- Bind the root document early (`. as $doc`); inside `select(...)` or nested streams, `.` changes scope.
- Put multi-line programs in a file and run `jq -f prog.jq doc.json` to avoid shell quoting bugs.
- `jq` math builtins take 0 arguments or `f(a; b)` form, e.g. `(map(. * .) | add) | sqrt` and `atan2(y; x)`. Use `python3` for heavier numeric analysis.

## Recipe: annotate one arena with another (`INDEX` join)

Join faces to their surface carriers:

```sh
jq -f face-surfaces.jq doc.json
```

```jq
# face-surfaces.jq: face id, surface id, surface kind
. as $doc
| INDEX($doc.geometry.surfaces[]?; .id) as $surface
| $doc.geometry.faces[]?
| [.id, .surface, ($surface[.surface].geometry | .value.kind // .kind // "absent")]
| @tsv
```

`INDEX(stream; key_expr)` builds `{key: record}` in one pass; `// "absent"` leaves dangling IDs visible.

## Recipe: group children under a parent

Count faces per shell without a quadratic scan:

```jq
. as $doc
| ($doc.geometry.faces // [])
| group_by(.shell)
| map({shell: .[0].shell, faces: length})
| .[] | [.shell, .faces] | @tsv
```

## Recipe: three-way join across an ID chain

Walk occurrences -> prototype bodies -> regions while tolerating gaps:

```jq
. as $doc
| INDEX($doc.model.product_definitions[]?; .id) as $definition
| ($doc.geometry.regions | group_by(.body) | map({key: .[0].body, value: map(.id)}) | from_entries) as $regions
| $doc.model.occurrences[]?
| . as $o
| ($definition[$o.prototype].bodies // [])[]
| [$o.id, ., (($regions[.] // [])[0] // "absent")]
| @tsv
```

## Recipe: join native and neutral arenas

Index a neutral arena and walk a native namespace:

```jq
. as $doc
| INDEX($doc.geometry.bodies[]?; .id) as $model
| $doc.native.<codec>.<arena>[]?
| [.id, (.model_ref // "" | $model[.].id // "unlinked")]
| @tsv
```

Inspect one record with `cadmpeg query item` first to confirm the exact codec, arena, and reference field names.
