# jq recipes for CADIR documents

Use `cadmpeg query` first:

- `query summary FILE`: identifies the artifact kind.
- `query counts FILE`: lists present arenas.
- `query item FILE ARENA [ID...] [--where PATH=VALUE ...] [--head N] [--fields a,b.c]`: fetches records or projects TSV columns. `--where` is typed equality and runs before `--head`. A missing field matches nothing, including `null`.
- `query group FILE ARENA --by PATH [--where PATH=VALUE ...]`: counts records by the value at `PATH`.
- `query schema file FILE ARENA`: prints inferred paths (`relation=ref|refs` marks `--follow` paths and join keys).
- `query graph FILE ARENA [ID...] [--hops N] [--follow PATH,...] [--reverse]`: traverses ID references.
- `query join FILE LEFT RIGHT --left-key PATH --right-key PATH`: joins two arenas.

Use `jq` for comparisons other than equality and for aggregations `query group` does not cover.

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

- Optional fields are omitted when unset; lists, maps, and sets are always present (even when empty). Guard optional fields with `(.name // "")` or `(.ends.start // empty)`.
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

`INDEX(stream; key_expr)` builds `{key: record}` in one pass; `// "absent"` keeps dangling IDs visible.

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
