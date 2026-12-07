# Coil evidence collection

Run `bash zread/read.sh` from the worktree root with the supplied CLI at
`zread/bin/cadmpeg`. Use an empty `zread/out`. The script needs Python 3,
GNU timeout, and the standard zlib module. It performs no build or network call.

The supervisor stops the worker after 2,680 seconds and allows 15 seconds for
termination. The worker removes its temporary directory on exit or termination.
Each dump has a 60-second timeout. Each query and inspection also has a
60-second timeout. Output writes reserve space for summary rows and stop at
20,000,000 bytes. A timeout can leave a partial output set. The summary header
is the first output write; each selected input gets a row after collection.
The temporary directory holds the label map, extracted archive, current dump,
stream bytes, and record window. The exit trap removes them.

## Outputs

- `summary.tsv`: label, Coil feature count, reached operand count, inspected
  record count, matching Coil loss count, graph loss count, and collection
  status. Counts describe the reached record closure, with a 512-record cap.
- `totals.tsv`: input, selected, and failed dump/query counts. Its absence
  indicates that the worker did not reach the end.
- `fNN.records.jsonl`: feature-label owners, consumed-sketch participants,
  ordered property references, and operands reached through qualified local
  references. Each row has a local record number. Record identities use local
  aliases. Scalar equality uses local symbols. Text is removed. Numeric
  dimensions, coordinate values, parameter values, and expressions stay private.
  Enumeration values and Boolean values remain available. Control fields and
  reference indexes remain available. References outside the listed typed
  arenas select structural RSE rows when available. Their payloads remain
  masked. References without an RSE row remain unresolved as indexes. A
  closure that reaches the record cap has status `closure_truncated`.
- `fNN.schema.tsv`: field paths, presence, and JSON types from `query schema`.
  Example cells are removed because they can contain private values.
- `fNN.windows.tsv`: record-relative windows, limited to 512 bytes per record,
  read with `inspect hex` from the expanded bulk payload. Only byte sequences
  that match known qualified references remain visible. `**` masks all other
  bytes, including text and numeric dimensions. Payload lengths and offsets
  establish reference placement without exporting dimensional values. Bulk
  expansion checks the decoder's recorded SHA-256. Unsupported compression
  produces `compression_unavailable`; extraction or joining failures produce
  a summary status. Raw byte windows never leave the temporary directory.
- `fNN.losses.tsv`: matched Coil refusal messages from the decoder's fixed
  vocabulary and the graph-closure message. Arbitrary diagnostic text stays
  private. The graph message is reduced to its fixed phrase.

## Decoder work after review

`feature/coil.rs` currently accepts only the type-2, 20-slot vector. Slot 0
must select the part-operation enumeration with type 5 and value 1. Slot 1
must select a one-member boundary patch. Slot 2 must select the zero-control
work-axis form. Admission then stops at slot 3 Boolean polarity. `decode.rs`
adds the general operation-graph loss independently. Native generic features
already retain the property references, save version, header, and state.
Typed properties retain enumerations, Booleans, axes, and selections. Parameter
records retain units, formulas, nominal values, and model values.

Compare slot types, reference placements, operation values, consumed-sketch
joins, and result-wrapper joins. Follow parameter unit and formula references
using equality symbols. Resolve the slot-5 selector grammar, then identify
which numeric slots drive each selector form. Determine the Boolean roles,
axis orientation, profile selection, end conditions, and input/result body
revisions before neutral admission. DE-13 in the open items lists these gaps.

The masked evidence can establish structure and joins. It cannot establish
pitch, height, taper, handedness polarity, or parameter units from raw numeric
values. Those meanings require controlled construction cases or evaluator
answers. Do not infer them from reference order or scalar equality alone.
After those meanings are established, record fixed layouts in
`docs/layouts/inventor.toml`, add neutral helical-sweep data under CADIR v11 if
needed, and map Coil through the owning feature and body-join modules. Keep
native operands and explicit losses for unresolved forms. Add targeted
admission and codec integration tests, then regenerate affected schemas and
goldens under the repository rules. This phase changes no decoder or IR code.
