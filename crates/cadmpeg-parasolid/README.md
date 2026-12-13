# cadmpeg-parasolid

`cadmpeg-parasolid` holds the Parasolid XT knowledge shared by the cadmpeg
format codecs. Parasolid is an embedded modelling kernel: Siemens NX `.prt`,
SolidWorks `.sldprt`, Solid Edge, and IronCAD documents carry XT streams inside
their own containers. This crate owns the stream grammar, the node-sequence
framing, the Deltas grammar, XMT identity and pointers,
the fixed-record layout profile, the node graph, the analytic and NURBS
carrier geometry, the carrier and topology model, the neutral IR projection
with its default identity, annotation, and projection profiles, the decode
driver, and the stream emitter. Host codecs keep their container extraction,
stream selection, native object models, loss vocabularies, report prose, and
the profiles in which they differ from the Parasolid defaults.

The crate also owns the `parasolid:` dialect rows and the schema-token
grammar, so hosts cannot disagree about the identity of one declaration.

Application code usually depends on the format codec. This crate is for codec
authors and for tools that inspect embedded XT streams directly.

## Install

```sh
cargo add cadmpeg-parasolid cadmpeg-core cadmpeg-ir
```

## Shared XT layer

- `records`: reads neutral-binary node sequences through the base and
  embedded schema field definitions.
- `deltas`: parses Parasolid Deltas stream headers, events, and trailers, and
  replays partition deltas.
- `topology`, `geometry`: classify topology node fields and decode geometry
  records.
- `pointer`, `xmt`, `precision`, `native`: variable-width native node
  pointers, stream-local node identities, modeller tolerances, and native
  record structures.
- `xt`: the stream, record-boundary, fact, identity, host-contract, and
  projection-policy types.
- `xt::layout_profile`: the Parasolid fixed-record layout profile, generated
  from `docs/layouts/parasolid.toml`.
- `xt::stream`, `xt::record`: transmit-header grammar and fixed-record
  boundaries.
- `xt::file`: the standalone transmit-file preamble: banner lines, `PART`
  sections, the declared `FORMAT`, and the transmit-stream start.
- `xt::graph`: the per-stream parse cache over `XtStream`, including Deltas
  pairing and primary-parse facts.
- `xt::topology`, `xt::carrier`: node-graph topology and the analytic, NURBS,
  intersection, blend, offset, support-UV, and completion carriers.
- `xt::emitted`: record readers and the B-rep projection passes that host
  decodes share. `xt::policy` holds the host identity, annotation,
  exactness, and stream policy the projection reads.
- `xt::project`: neutral IR projection of topology, annotations, unresolved
  carriers, and retained unknown streams.
- `xt::transfer`: the transmit-stream material beyond the face graph: wire
  bodies, wireframe edges, free vertices, coedge-local curves, GROUP records,
  attribute rows (one row per field) with their owner targets, the
  topology attribute-list checks, and the system colour and name rows. Each pass takes the host profiles and returns its drop counts or
  issues. The attribute and GROUP passes mint identities from the profile
  format and a per-stream label the host supplies.
- `xt::driver`: the host-facing decode entry point. The host supplies its
  identity and annotation profiles, stream handles, fixed-record profile, codec
  format, and hooks for its native model, selection policy, source metadata,
  entity admission, and retained-byte accounting. The driver runs the wire,
  free-vertex, and coedge-local curve passes for every host, and returns the
  neutral IR and ordered fact channels; it constructs no loss note.
- `xt::encode`: the XT stream emitters. The host supplies an `EmitterProfile`
  with its schema token, scales, markers, terminator policy, colour
  attribute family, and product label. `write_transmit_stream` states the neutral-binary
  transmit form with the base-13006 field lists, including swept, spun, and
  offset surfaces over written supports, and surface intersections with
  their charts, hard limits, and complete support-UV lanes. `writable_model` states each placed carrier
  as its basis with the placement applied and each cached procedural carrier
  other than a chart-cached intersection as its cache, and omits each
  unreferenced carrier with no record family, before either writer runs.

## Documentation

- [API documentation][docs]
- [Parasolid transmit-stream specification][spec]
- [Architecture and crate map][architecture]
- [Clean-room and legal policy][legal]
- [Repository][repo]

Requires Rust 1.88 or later. Licensed under Apache-2.0.

Parasolid and other product names are trademarks of their respective owners. cadmpeg uses them solely to identify target file formats and is unaffiliated with any CAD vendor. See the [clean-room and legal policy][legal].

[architecture]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/architecture.md
[docs]: https://docs.rs/cadmpeg-parasolid
[legal]: https://github.com/cadmpeg/cadmpeg/blob/main/LEGAL.md
[repo]: https://github.com/cadmpeg/cadmpeg
[spec]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/parasolid.md
