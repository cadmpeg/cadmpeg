# cadmpeg-parasolid

`cadmpeg-parasolid` provides the shared Parasolid XT parsing, modeling, projection, and emission layer used by cadmpeg format codecs. It owns the `parasolid:` dialect registry, schema-token grammar, binary and Deltas framing, node-graph and geometry decoding, neutral IR projection, decode driver, and transmit-stream emitter, while host codecs retain container extraction, stream selection, native object models, loss vocabularies, and host-specific profiles.

Application code normally depends on a format codec crate (`cadmpeg-codec-nx`, `cadmpeg-codec-sldprt`, `cadmpeg-codec-solidedge`, `cadmpeg-codec-ironcad`, or `cadmpeg-codec-xt`). Use `cadmpeg-parasolid` when authoring codecs or inspecting embedded XT streams directly.

## Install

```sh
cargo add cadmpeg-parasolid cadmpeg-core cadmpeg-ir
```

## Shared XT layer

| Module | Responsibility |
| --- | --- |
| `stream` | Parses transmit-header grammar. |
| `records` | Reads neutral-binary node sequences using base and embedded schema field definitions, and frames Deltas stream headers, events, and trailers. |
| `deltas` | Projects Deltas events and replays partition deltas. |
| `topology`, `geometry` | Classify topology node fields and decode geometry records. |
| `pointer`, `xmt`, `precision`, `native` | Represent variable-width native node pointers, stream-local node identities, modeller tolerances, and native record structures. |
| `xt` | Defines stream, record-boundary, fact, identity, host-contract, and projection-policy types. |
| `xt::layout_profile` | Provides the Parasolid fixed-record layout profile generated from [`docs/layouts/parasolid.toml`][layout]. |
| `xt::record` | Parses fixed-record boundaries. |
| `xt::file` | Parses standalone transmit-file preambles (banner lines, `PART` sections, declared `FORMAT`, and transmit-stream start). |
| `xt::graph` | Maintains the per-stream parse cache over `XtStream`, including Deltas pairing and primary-parse facts. |
| `xt::topology`, `xt::carrier` | Model node-graph topology and analytic, NURBS, intersection, blend, offset, support-UV, and completion carriers. |
| `xt::emitted`, `xt::policy` | Implement shared B-rep record readers and projection passes governed by host identity, annotation, exactness, and stream policies. |
| `xt::project` | Projects topology, annotations, unresolved carriers, and retained unknown streams into neutral IR. |
| `xt::transfer` | Runs post-face-graph passes (wire bodies, wireframe edges, free vertices, coedge-local curves, `GROUP` records, attribute rows, attribute-list checks, and system color and name rows), minting attribute and group IDs from the host profile format and stream label. |
| `xt::driver` | Provides the host-facing decode entry point: accepts host profiles, stream handles, fixed-record profile, and hooks; runs wire, free-vertex, and coedge-local curve passes; and returns neutral IR and ordered fact channels without constructing loss notes. |
| `xt::encode` | Implements transmit-stream emission (`EmitterProfile`, `write_transmit_stream`, `writable_model`): emits neutral-binary streams with base-13006 field lists (including swept, spun, offset, and intersection surfaces), converts placed carriers to basis-with-placement and cached procedural carriers (except chart-cached intersections) to their caches, and omits unreferenced carriers with no XT record family. |

## Documentation

- [API documentation][docs]
- [Parasolid transmit-stream specification][spec]
- [Parasolid layout table][layout]
- [Architecture and crate map][architecture]
- [Clean-room and legal policy][legal]
- [Repository][repo]

Requires Rust 1.89 or later. Licensed under Apache-2.0.

Parasolid and other product names are trademarks of their respective owners. cadmpeg uses them solely to identify target file formats and is unaffiliated with any CAD vendor. See the [clean-room and legal policy][legal].

[architecture]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/architecture.md
[docs]: https://docs.rs/cadmpeg-parasolid
[layout]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/layouts/parasolid.toml
[legal]: https://github.com/cadmpeg/cadmpeg/blob/main/LEGAL.md
[repo]: https://github.com/cadmpeg/cadmpeg
[spec]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/parasolid.md
