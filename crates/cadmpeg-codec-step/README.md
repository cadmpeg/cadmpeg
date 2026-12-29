# cadmpeg-codec-step

`cadmpeg-codec-step` reads and writes ISO 10303-21 STEP Part 21 exchange files for AP203 (editions 1 and 2), AP214, and AP242 (editions 1 through 3) through [`cadmpeg-ir`][ir].

[`StepCodec`] implements both [`Codec`] and [`Encoder`], resolving the target [`StepSchema`] through `Encoder::plan`.

<!-- generated: capability step -->

Support: L8 ([ladder](https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#step-part-21)).

<!-- /generated: capability step -->

## Install

```sh
cargo add cadmpeg-codec-step cadmpeg-ir
```

## Decode

```rust,no_run
use std::fs::File;

use cadmpeg_codec_step::StepCodec;
use cadmpeg_ir::{Codec, DecodeOptions};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut input = File::open("part.step")?;
    let result = StepCodec::default().decode(&mut input, &DecodeOptions::default())?;

    for loss in &result.report().losses {
        eprintln!("{:?}: {}", loss.severity, loss.message);
    }
    println!("{} bodies", result.ir().geometry.bodies.len());
    Ok(())
}
```

Decode reads the clear text, a GZIP stream of it (`.stpZ`), and a ZIP package (`.stpZ`, `.stpA`) that has one root exchange (see [specification][spec], section 1). It transfers millimetre-normalized analytic and NURBS geometry, connected solid, sheet, and wire topology with pcurves, product definitions and occurrences, AP242 tessellation, layers, colors, visibility, and PMI. `FILE_DESCRIPTION`, `FILE_NAME`, and `FILE_SCHEMA` header strings store as source attributes (see [specification][spec], section 6). Named opaque records retain identity and byte spans.

## Encode

```rust,no_run
use std::fs::File;

use cadmpeg_codec_step::StepCodec;
use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeInput, Encoder};
use cadmpeg_ir::CadIr;

fn write_step(ir: &CadIr, path: &str) -> Result<(), Box<dyn std::error::Error>> {
    let mut output = File::create(path)?;
    StepCodec::default()
        .plan(EncodeInput::new(ir, None).with_target(TargetRequest::Explicit("step:ap242-e2")))?
        .write_to(&mut output)?;
    Ok(())
}
```

Plan and write through [`Encoder::plan`] to validate the target schema and receive both bytes and an [`ExportReport`][export-report].

Supported output:

- **Geometry:** planes, cylinders, cones, spheres, tori, rational and non-rational NURBS surfaces; lines, circles, ellipses, parabolas, hyperbolas, and NURBS curves. Shared carriers reuse STEP instances.
- **Topology:** solid, sheet, and wire bodies, standalone geometry, coedge pcurves, and rigid and similarity body placement. Open edges whose endpoint gap is within context uncertainty split at their parameter midpoint so both endpoints stay distinct.
- **Product and presentation:** product definitions and occurrences, AP242 tessellation, visibility, layers, named colors, and semantic or presentation PMI where the target protocol supports them. Unclaimed bodies attach to the root product (or a synthesized model product) with `step/product.body-without-representation`.
- **Procedural fallback:** evaluable procedural surfaces and curves with finite domains (other than helices, which take the fitted-helix path) sample into cubic B-spline carriers while keeping source parameter domains for trim pcurves, reporting `geometry.procedural-sampled-to-bspline` (bounded by per-export refinement and sample budgets).
- **NURBS knot joins:** internal knots of multiplicity `degree + 1` with matching endpoint poles and positive weights fold to multiplicity `degree` while keeping exact parameterization.

### Units and metadata

Coordinates export unchanged in a millimetre representation context whose uncertainty equals the IR linear tolerance (angles in radians and steradians). Supply geometry in millimetres before export.

[`StepWriteOptions`] sets `FILE_NAME` fields. An absent timestamp emits `1970-01-01T00:00:00` for deterministic output. `product_name` populates `FILE_NAME` and, when no product definitions exist, the single `PRODUCT`. Body names map to solid and shell-based surface model item names on write and read back on decode.

### Part properties and layer membership

The writer writes BOM properties as user-defined attributes of each emitted
product definition. AP203 edition 1 has no `GENERAL_PROPERTY` and reports
`product.bom-property-omitted`. The same code reports properties whose product
definition has no output carrier, whose value is empty, or whose name is reserved
for semantic text, validation properties, or material properties. Spaces around
a reserved name do not count. STEP does not identify which attributes a parts
list uses, so these properties decode as source attributes.

STEP user-defined part attributes with one text, integer, or real value retain
their name and value on write. Other source attributes remain subject to
`attribute.source-record-not-written`. A separate product title reports
`product.title-omitted`.

Material name and density use CAx-IF material properties, except in AP203
edition 1. Density uses kilograms per cubic millimetre. An explicit part density
takes precedence over material density. `material.property-not-written` reports
a conflicting material density, mass, centre of mass, inertia, friction,
restitution, unsupported targets, repeated material records for one definition,
and materials without an emitted product definition.

A layer that names a body's mesh uses the mesh item carrier. A hidden body also
hides its mesh. An item scoped to one occurrence is assigned to the shared
carrier once; `layer.item-instance-widened` reports this change of scope.
`layer.item-without-carrier` names each omitted layer item by kind and identity.

### Saved views

A saved 3D view of a model, which no drawing sheet lists, decodes as a drawing
record of the kind view: its name, camera, section plane, and what it shows. A
view names products, occurrences, bodies, and dimensions. Other annotations have
no neutral member in a view, and `drawing.view-annotations-unnamed` gives their
number for each view. `drawing.view-count-differs` reports a file that states
another number of views than it holds. The default view is the source setting
`step:default_view`, with `drawing.default-view-unstated`. A view without one
camera keeps its name, and `drawing.fact-unstated` names what is missing.

The writer writes saved views to AP242 as cameras in separate
`DRAUGHTING_MODEL` records named by `MODEL_GEOMETRIC_VIEW`. It writes parallel
and perspective cameras, one section plane, hidden-line removal, view visibility,
a default view, and supported links to shapes and dimension presentations.
`presentation.drawing-camera-assumed` reports computed windows, clipping planes,
and absent origins. `presentation.drawing-reduced` names omitted targets,
settings, scales, and curves, and unnamed views, whose draughting models have
made-up names. `presentation.drawing-records-omitted` names views
without usable axes or extents, views whose computed camera lengths do not define a
finite valid volume, and views omitted by AP203 or AP214.

### PMI paths and parameter values

A curve-length dimension retains its edge path. Connected occurrence paths use
`MULTI_LEVEL_REFERENCE_DESIGNATOR` for nested component targets. Disconnected
paths have no writable target and report `pmi.annotation-not-written`.

A parameter-bound nominal uses the cache selected by the active configuration
and arrangements. It uses the parameter's tolerance when the dimension states
none. Negated parameters reverse the deviations
and their order, and leave out a fit, whose zone is about a positive size;
`pmi.annotation-reduced` reports the fit. A parameter of unknown or incompatible quantity supplies
neither a nominal nor a tolerance. `pmi.annotation-reduced` reports the severed
parameter link, including when its stored value is written.

### Losses and errors

Review [`ExportReport::losses`] and [`ExportReport::census`] (`EntityCensus::total`) before accepting output:

- faces on unknown surfaces and edges without typed 3D curves are omitted;
- non-rigid body transforms and non-rigid or scaled root occurrence placements report losses;
- native-only pcurve metadata, textures, shaders, source attributes, and retained opaque records report losses;
- unsupported procedural definitions emit solved carriers with a loss;
- a solid region whose shell roles [`StepWriteOptions`] marks undecided keeps its stated shell order, with `topology.region-shell-order-assumed`;
- a void that several solids of a region can hold is written into the solid that [`StepWriteOptions`] names, with `topology.region-void-owner-assumed`;
- signed sphere radii and nonstandard torus minor radii normalize to valid STEP parameters.

An empty or unrepresentable model produces a valid empty representation with a warning. Output streams directly to the sink; I/O failures return `cadmpeg_ir::codec::write::EncodeError::Io` and may leave a partial file.

## Documentation

- [API documentation][docs]
- [Format support profile][support]
- [Format specification][spec]
- [Open items][open-items]
- [Architecture][architecture]
- [Clean-room and legal policy][legal]
- [Repository][repo]

Requires Rust 1.89 or later. Licensed under Apache-2.0.

[architecture]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/architecture.md
[docs]: https://docs.rs/cadmpeg-codec-step
[export-report]: https://docs.rs/cadmpeg-ir/latest/cadmpeg_ir/report/struct.ExportReport.html
[ir]: https://docs.rs/cadmpeg-ir
[legal]: https://github.com/cadmpeg/cadmpeg/blob/main/LEGAL.md
[open-items]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/step-open-items.md
[repo]: https://github.com/cadmpeg/cadmpeg
[spec]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/step.md
[support]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#step-part-21
[`Codec`]: https://docs.rs/cadmpeg-ir/latest/cadmpeg_ir/codec/trait.Codec.html
[`Encoder`]: https://docs.rs/cadmpeg-ir/latest/cadmpeg_ir/codec/write/trait.Encoder.html
[`Encoder::plan`]: https://docs.rs/cadmpeg-ir/latest/cadmpeg_ir/codec/write/trait.Encoder.html#tymethod.plan
[`ExportReport::census`]: https://docs.rs/cadmpeg-ir/latest/cadmpeg_ir/report/struct.ExportReport.html#structfield.census
[`ExportReport::losses`]: https://docs.rs/cadmpeg-ir/latest/cadmpeg_ir/report/struct.ExportReport.html#structfield.losses
[`StepCodec`]: https://docs.rs/cadmpeg-codec-step/latest/cadmpeg_codec_step/struct.StepCodec.html
[`StepSchema`]: https://docs.rs/cadmpeg-codec-step/latest/cadmpeg_codec_step/enum.StepSchema.html
[`StepWriteOptions`]: https://docs.rs/cadmpeg-codec-step/latest/cadmpeg_codec_step/struct.StepWriteOptions.html
