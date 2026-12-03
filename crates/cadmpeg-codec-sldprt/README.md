# cadmpeg-codec-sldprt

`cadmpeg-codec-sldprt` reads SolidWorks part documents, and the component
structure of assembly documents, into [`cadmpeg-ir`][ir] and writes supported
IR changes back to `.sldprt`. It
transfers B-rep topology, analytic and NURBS carriers, display meshes,
appearances, selected document attributes, Keywords XML feature history, and
ResolvedFeatures sketch-entity records.

<!-- generated: capability sldprt -->

Support: L3 ([ladder](https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#solidworks-sldprt)).

<!-- /generated: capability sldprt -->

## Install

```sh
cargo add cadmpeg-codec-sldprt cadmpeg-ir
```

## Decode

```rust,no_run
use std::fs::File;

use cadmpeg_codec_sldprt::SldprtCodec;
use cadmpeg_ir::{Codec, DecodeOptions};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut input = File::open("part.sldprt")?;
    let decoded = SldprtCodec.decode(&mut input, &DecodeOptions::default())?;

    println!(
        "{} bodies, {} faces, {} diagnostics",
        decoded.ir().geometry.bodies.len(),
        decoded.ir().geometry.faces.len(),
        decoded.report().losses.len(),
    );
    Ok(())
}
```

Read `decoded.report()` before trusting geometry. A successful call can return a
partial model with warnings. Unsupported surface and curve carriers retain
their topology as opaque geometry linked to preserved source bytes. If no
Parasolid body stream produces a graph, the result contains container metadata
and blocking geometry diagnostics.

Set `DecodeOptions::depth` to `DecodeDepth::Container` to skip geometry.
`Codec::inspect` offers a
lighter inventory of compressed blocks, section-directory entries, cache
cells, payload families, and embedded Parasolid schemas.

## Data model

An `.sldprt` file contains an outer header, raw-DEFLATE blocks protected by
CRC-32, a cache-cell grid, and a tail section directory. Blocks can contain
Parasolid streams, XML, SW Objects records, previews, tessellation, or opaque
payloads.

The decoder groups related Parasolid `partition` and `deltas` body streams by
site, excluding ghost and ResolvedFeatures sections. It decodes each site,
selects the active configuration's source partition when identified, and
merges alternate sites as configuration-specific bodies. A sole non-ghost
partition is active when no configuration supplies a source index. Multiple
unselected partitions retain site-qualified model identities and leave active
geometry identity unresolved. Attribute-id references resolve into the
`CadIr` topology and geometry arenas. Parasolid model lengths use metres;
`CadIr` geometry uses the document’s IR units and decoded coordinates are
expressed in millimetres. Provenance and exactness annotations identify source
streams, record offsets, and derived entities such as reconstructed pcurves and
periodic seams.

Typed transfer covers analytic carriers, NURBS, swept and spun surfaces that
resolve to NURBS, recursive offset surfaces, constant-radius rolling-ball
blends, variable-radius blend result faces through solved NURBS carriers, and
validated surface-intersection curves. Other unsupported families remain
opaque. Procedural constructions retain typed and opaque support surfaces even
when no topological face owns the support. The decode report records opaque
carriers, synthetic body grouping, trim reconstruction limits, and appearance
ambiguity.

## Encode

```rust,no_run
use std::fs::File;

use cadmpeg_codec_sldprt::SldprtCodec;
use cadmpeg_ir::codec::write::{EncodeInput, Encoder};
use cadmpeg_ir::{Codec, DecodeOptions};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut input = File::open("part.sldprt")?;
    let decoded = SldprtCodec.decode(&mut input, &DecodeOptions::default())?;

    // Edit supported fields in decoded.ir().

    let mut output = File::create("part-edited.sldprt")?;
    SldprtCodec
        .plan(EncodeInput::new(decoded.ir(), Some(decoded.source_fidelity())))?
        .write_to(&mut output)?;
    Ok(())
}
```

`SldprtCodec` implements `Encoder` through `plan` → `write_to`. Encoding with
the retained `source_fidelity` sidecar replays an unchanged source image byte
for byte after an integrity check, and patches supported edits in place.
Geometry-only changes may retain or patch the native Parasolid partition when
the entity graph and provenance permit it. Container regeneration reuses the
`file_id` and the local, central-directory, and end-of-directory signature
tokens of a proved retained envelope. For source-less IR or an unproved
envelope it derives a nonzero `file_id` from a SHA-256 of the written members
and three nonzero, distinct tokens from that `file_id`, and charges
`export:record.residual-unavailable` naming each one. A member with no source
member takes a placeholder time/date word and `internal_attrs`, charged the
same way. Open item CM-16 holds the rules these fields lack. No serializer
writes a saved property: each property carrier is written as its retained
record stores it, and each saved property that carrier does not hold as the
document states it is charged.

An edit of a retained part is a difference of the document's `design` from the
`design` of the decoded retained source, record by record and field by field.
The writer writes these edits into the stored records:

| Edit | Stored record |
| --- | --- |
| The expression of a parameter: a literal, one reference, or SolidWorks text | Keywords text, feature-input scalar, PMI dimension |
| The name of a feature | Keywords record and the serialized object name, with the references to the feature's parameters |
| The stated suppression of a feature | Keywords record |
| The cleared reversal of an extrusion | End-spec word in each lane, `Reverse` property |
| The curve of a planar sketch entity | Parasolid stream of the feature-input lane |
| The curve of a spatial sketch entity | Feature-input point record |
| The name of a configuration | Keywords record, document XML |
| The value of a parameter in a configuration | Scalar of the configuration's lane |
| The active configuration | Document XML |

Each edit is written whole or not at all. An `export:edit.dropped` loss names
the path of each difference that is no such edit, and of each edit that no
stored record carries, with the reason: a rename of a configuration or a new
active configuration beside a configuration manifest, a curve of a sketch that
no Parasolid stream holds, or a record that states more than one feature. The
other edits are written. The value of a parameter that depends on an edited one
is written with it. A field that an edit derives, such as the status of a
state, the order of a timeline, or the name of the sketch a feature holds, is
no edit of its own. An edit of a native record is written where no `design`
edit writes the same field. Where the document has no edit but ones that no
stored record carries, the output is the stored part.

The writer has no modeling kernel: an edit that shapes the solid is written
over the stored solid and the stored curves.

The decoder reads the written part once, and the part must state each written
edit. Where no geometry, no native record and no active configuration is edited,
each other record of the design must be that of the source with the edits
applied; a number may differ by the rounding of a unit change. What the decoder
derives again from the stored solid and curves, which an edit can contradict, is
not compared: the operation of a feature whose reversal or parameter is edited,
the Boolean result of an extrusion beside a suppression, and what a dimension
measures. A part that does not decode or that states another design is not
written.

An edited compound-file part is written into a native envelope, and
`export:native.records-omitted` names each compound-file stream that the write
neither generates nor replaces.

An edited part that the patch path cannot write, or that it writes on another
dialect than the source's, is synthesized without its SolidWorks history:
`export:native.records-omitted` names each native record that the synthesis
does not write, outside the `unknowns` arena, and the degraded reason of the
synthesized write path states why the patch declined. Where the synthesis also refuses the part, or lands on another
dialect than the source's, the output is the stored part. One
`export:edit.dropped` loss (severity error) per arena names each record that
the document adds, removes or edits against the decoded source; where no
record differs, one such loss names the file.
`cadmpeg convert --reject-lossy=export` refuses such a write;
`--reject-errors` does not, because it judges the written file's check
findings, not export losses.

The writer regenerates no state. When it writes an edit that shapes the stored
solid, it marks the configuration of that solid, the active one for a model
edit, `swConfigurationNeedsUpdate="YES"` in the retained `swSolidWorks`
document or in the configuration row the synthesis generates, and an
`export:evaluation.stale` loss names the written edits. An edit that shapes no
solid, such as a dimension display, takes no mark. A configuration whose evaluation the document states
`Stale` or `Failed` takes the same mark; where no written row takes it, an
`export:evaluation.stale` loss names the evaluation. The native envelope
stores at most 65535 members and 32-bit offsets: a section past these limits,
or with a name the envelope cannot encode, is not written, and an
`export:value.unwritable` loss names it.

For a part read from CADIR JSON with its decode sidecar, the writer compares
`design` with the decode of the retained source and patches the edits it can
state. It reports `export:edit.dropped` for other edits. Where the patch
declines the document, including when the retained source does not decode,
the writer synthesizes the part without SolidWorks history. If synthesis also
fails, it writes the stored part and reports `export:edit.dropped`.

Semantic regeneration accepts solid bodies with at most five regions and at
most six shells per solid region. Sheet regions require exactly one shell. It
writes analytic and non-periodic NURBS geometry, body and face base colors,
selected document attributes, sequential triangle strips, feature history, and
retained feature-input payloads. Unsupported IR shapes return
`CodecError::NotImplemented`; malformed references and invalid retained data
return `CodecError::Malformed`. Body transforms must be right-handed and rigid
because the writer bakes them into model-space geometry.

## Links

- [API documentation][docs]
- [Format support][support]
- [Format notes][spec]
- [Repository][repo]
- [Clean-room and legal policy][legal]

Requires Rust 1.88 or later. Licensed under Apache-2.0.

SolidWorks and Parasolid and other product names are trademarks of their
respective owners. cadmpeg uses them only to identify the file formats this
codec targets and is not affiliated with, endorsed by, or sponsored by any CAD
vendor. See the [clean-room and legal policy][legal].

[docs]: https://docs.rs/cadmpeg-codec-sldprt
[ir]: https://docs.rs/cadmpeg-ir
[legal]: https://github.com/cadmpeg/cadmpeg/blob/main/LEGAL.md
[repo]: https://github.com/cadmpeg/cadmpeg
[spec]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/sldprt.md
[support]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#solidworks-sldprt
