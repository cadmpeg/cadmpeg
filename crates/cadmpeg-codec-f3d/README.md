# cadmpeg-codec-f3d

`cadmpeg-codec-f3d` decodes Autodesk Fusion `.f3d` archives into `CadIr` and
encodes supported `CadIr` documents back to `.f3d`. The codec covers ZIP
container metadata, ASM B-rep topology, analytic and cached NURBS geometry,
body transforms, design and sketch records, construction history, and
appearances. Multi-document `.f3z` archives decode into one merged document.

<!-- generated: capability f3d -->

Support: L5 ([ladder](https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#fusion-360-f3d)).

<!-- /generated: capability f3d -->

## Install

```sh
cargo add cadmpeg-codec-f3d cadmpeg-ir
```

## Decode

```rust,no_run
use cadmpeg_codec_f3d::F3dCodec;
use cadmpeg_ir::{Codec, DecodeOptions};
use std::fs::File;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut input = File::open("part.f3d")?;
    let result = F3dCodec.decode(&mut input, &DecodeOptions::default())?;

    for loss in &result.report().losses {
        eprintln!("{:?}: {}", loss.severity, loss.message);
    }
    println!("{} bodies", result.ir().geometry.bodies.len());
    Ok(())
}
```

The result holds the decoded `CadIr` and a `DecodeReport`. Read
`report.losses` before trusting geometry. Set
`DecodeOptions::depth` to `DecodeDepth::Container` for archive metadata
without B-rep decoding, or to `DecodeDepth::Geometry` for geometry and
products without design intent.
`F3dCodec::inspect` returns classified ZIP entries and B-rep header facts.

For an F3Z archive, `F3dCodec::open_archive` accepts a `DecodeContext` and its
root `View`. Use `cadmpeg-core` to create the context and its `DecodeArena`.
It scans the directory, manifest, and reference data without
model decoding. Keep the input and the context's expansion arena alive while
the returned `F3zSession` is in use. `members()` lists stable archive paths,
roles, uncompressed lengths, and outgoing references. The model root is first.
Drawing and skipped entries have no member model.

Call `decode_member(id)` on caller-owned threads. Each call uses private decode
counters and a private scan cache. Its result holds the document, report body,
and losses, or the member error. Submit one result for every listed entry to
`compose`, in any arrival order. Composition follows the root's occurrence
reference order and returns the same finalized `DecodeResult` as `Codec::decode`.

Member charges are speculative until composition. Composition replays them
at their original traversal positions against one cumulative archive budget.
Unreachable members add no decode charges. If a changed budget alters optional
history enrichment, a charge refuses, or derived address spaces need rebinding,
composition runs that member through the same decoder with the current budget.
This keeps the output and resource refusal site independent of arrival order.
Install a thread-local observer with `observe_f3z_members`. Its
`F3zMemberObserver` callbacks bracket `F3zPhase::Scan`, `Classify` and
`SessionOpen`, then each member decode. Callers measure elapsed time between
callbacks. The preparation callbacks have default implementations. The outer
scan callbacks also occur for a single-document F3D input, before its kind is
known.

Classification inflates and scans each F3D member once. The same pass reads the
dialect layers, the member references and the placement role. The session keeps
those owned facts, charged as entities, and drops the scan. Opening the member
list reads no member again.

The session retains the compressed source archive and directory metadata.
Member scans use temporary arenas. Reopened scans preserve their original
address-space identities. Raw member expansions, parsed streams and scan caches
are released after each operation. Member results retain only the decoded
payload, source fidelity and compact resource trace. Normal `Codec::decode`
decodes reachable members during composition and moves each definition into
the output once. Composition releases template caches and unused member
results after reference traversal.

`F3zDecodedMember::retained_bytes_estimate()` counts compact JSON bytes for the
document, report fields and source fidelity, plus the member ID and trace
storage. Failed results use their error text length; skipped results have no
payload. The estimate excludes allocator overhead and unused capacity.
`F3zSession::largest_member_working_bytes_estimate()` gives the largest readable
model archive length plus its inner directory's declared expanded lengths;
it excludes parsed records and output. These deterministic estimates are not
RSS bounds. Callers can gate later parallel decode by the working estimate plus
retained result estimates.

### Assembly joints

A joint connector holds its solved frame in the target's coordinates. In an
F3Z member, a member-root connector names the member definition. An in-context
connector includes the owner's path when the assembly places it once.

Rigid groups keep locator ordinals in source order, starting at zero.
`f3d:locator.<ordinal>` contains a slash-separated path, a colon, and
twelve space-separated affine coefficients in row order. The translation
column uses millimetres. `f3d:unresolved_member.<ordinal>` contains the path
for a locator without a corresponding held occurrence.

## Pipe source properties

Pipe features project as neutral Sweeps. Existing circular projections keep
their established section and extent readings. Other Pipes retain independently
decoded operation, path, and bounded fractions. An explicit circular shape and
valid dimensions supply a generated circular section independently of path and
extent readiness. Other section constructions remain unresolved.

For those partial projections, `source_properties["pipe:source"]` is JSON with
`scopes`, `owners`, `groups`, `observation`, `section_shape`, and `parameters`.
It retains complete decoded source records, ordered references, raw shape
values, point inputs, offsets, and the original parameter expressions. Missing
and duplicate joins retain their available candidates. The observation contains
independent prefix fields, admitted owner candidates by ordinal, decoded point
records, marked prefix references, and an independently framed section tag.
Its indexes and offsets use source
identity and source coordinates.

The `pipe:forward-fraction`, `pipe:reverse-fraction`, `pipe:section-size-cm`,
`pipe:section-thickness-cm`, and `pipe:is-hollow` properties expose uniquely
decoded controls. Dimensions remain in centimetres, including inactive wall
thickness. Each original source property remains available.

`feature.pipe-path-parameterization-assumed` records the reading of forward and
reverse values as neutral along and against fractions. Out-of-range values
remain source properties and leave the neutral extent unresolved. Required
`path_tangent` and `linearize` controls assume false with separate loss codes.
DR-31 records the remaining placement and control questions.

## Encode

```rust,no_run
use cadmpeg_codec_f3d::F3dCodec;
use cadmpeg_ir::codec::write::{EncodeInput, Encoder};
use cadmpeg_ir::{Codec, DecodeOptions};
use std::fs::File;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut input = File::open("part.f3d")?;
    let result = F3dCodec.decode(&mut input, &DecodeOptions::default())?;

    // Edit supported fields in result.ir().

    let mut output = File::create("part-edited.f3d")?;
    F3dCodec
        .plan(EncodeInput::new(result.ir(), Some(result.source_fidelity())))?
        .write_to(&mut output)?;
    Ok(())
}
```

Decode retains the source archive and a semantic baseline. Encoding with the
retained `source_fidelity` sidecar replays an unchanged archive byte for byte
and patches supported edits in place. Encoding `CadIr` without that sidecar
writes a canonical archive for the supported source-less profile.

## Data model

The Design body map selects every B-rep blob that contributes bodies.
Extension does not choose the model: `.smb` and `.smbh` are both ASM streams.
History streams are selected independently by the ASM header flag, and every
selected history graph is decoded. Without body-map bindings, a unique
history-bearing stream or a single BREP is the only fallback. The decoder
frames each selected SAB slice and builds each topology chain from bodies
through vertices and points. ASM model-space lengths become millimetres in
`CadIr`. Directions, ratios, angles, knots, weights, and UV parameters keep
their native scale.

Typed transfer covers analytic carriers, cached NURBS, selected procedural
definitions, design and sketch records, typed ASM history, source attributes,
and Protein appearances. Records that block faithful transfer land in
`DecodeReport::losses`. Useful passthrough carrier bytes stay as
`UnknownRecord` values. Failed SAB framing or geometry decoding still returns
container metadata and retained source data, with blocking geometry and
topology losses.

Generic appearance transparency maps to the opacity channel of the CADIR base
colour. The RGB channels stay unchanged. An absent transparency property keeps
the colour carrier's alpha. Prism transmission colour, attenuation distance,
and IOR do not define a scalar opacity.

## Documentation

- [API documentation][docs]
- [Format support][support]
- [Format notes][spec]
- [Clean-room and legal policy][legal]
- [Repository][repo]

Requires Rust 1.88 or later. Licensed under Apache-2.0.

Autodesk and Autodesk Fusion and other product names are trademarks of their
respective owners. cadmpeg uses them only to identify the file formats this
codec targets and is not affiliated with, endorsed by, or sponsored by any CAD
vendor. See the [clean-room and legal policy][legal].

[docs]: https://docs.rs/cadmpeg-codec-f3d
[legal]: https://github.com/cadmpeg/cadmpeg/blob/main/LEGAL.md
[repo]: https://github.com/cadmpeg/cadmpeg
[spec]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md
[support]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#fusion-360-f3d

### Saved display poses

The native `f3d.display_poses` arena retains root-design scene override rows. Each record has `stream`, `byte_offset` relative to that stream, an alternating component-definition/carrier `path`, a row-major 4×4 `transform` in millimetres, and `binding`. A bound row has `binding = {"state":"bound","occurrence":"…"}`. Ambiguous and unbound rows have their respective state and carry no occurrence id. Neutral occurrence transforms retain their stored-pose projection. Consumers can select either pose source.

Binding runs after archive composition. Synthetic member roots can share the placing occurrence's path; their rows retain an ambiguous state. Member scene states remain separate from the root design's displayed state. The reader reports counted grammar refusals once per stream and counted ambiguous or unbound rows after binding.

## Manufacture definitions

The reader reads Iron.Document XML under plain and bracketed Toolpath workspace
paths. Parent-linked object records and nested sections supply setups and ordered
operations. The native definition arenas hold derived setups, operations, tools, and parameters.
The native `cam_setups`, `cam_operations`, and `cam_tools` arenas retain the ordered
source definitions, stock and WCS parameters, tool and holder attributes,
selection XML, record byte ranges, strategy names, and computed-path validity.
F3Z members have separate CAM identity namespaces and source member paths.

Parameters keep their source expressions as Fusion CAM expression tokens.
Unclassified numbers keep their source numeric value. Native parameter records
keep the exact evaluated text and XML spelling. Face strategies map to plane
milling. A parameter's quantity is the unit suffix of its expression literal (`mm`, `cm`,
`in`; `mmpm`, `cmpm`, `inpm`; `rpm`); its `value` is in millimetres, millimetres
per minute, or revolutions per minute whatever the suffix. Any other suffix is unread (`cam.parameter-unit-unread`).
Feeds convert from millimetres per minute to millimetres per second; spindle speeds
convert from revolutions per minute to radians per second. Unitless cutter dimensions use an assumed millimetre reading with
`cam.tool-unit-assumed`. An unread tool unit leaves cutter dimensions absent
with `cam.tool-unit-unread`. Other unitless parameters keep their numeric value.

Malformed or oversized XML, and definitions that do not project onto native
records, produce `cam.document-unreadable`; resource refusals propagate.
Named losses record assumed section ownership, synthesized setups, repeated tool
bindings, and tool-number bindings. Native geometry selections produce
`cam.selection-unresolved`. A stock offset mode other than `simple` produces
`cam.stock-offset-mode-unread`. Record forms and strategy names the format
does not state stay native and produce `cam.record-form-unread`. Computed motions, NC code, machine definitions,
slice data, and simulation results remain in the retained archive.
