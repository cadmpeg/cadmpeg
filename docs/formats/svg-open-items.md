<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# Scalable Vector Graphics open items

### SV-1. CSS stylesheet cascade and presentation appearance transfer

**Question.** Should additional CSS selectors (descendant/child combinators,
attribute selectors), stroke width/dash patterns, and the full CSS Color 4
keyword/color-space grammar project into CADIR?

**Known.** Bounded `<style>` rules (type, `.class`, `#id`, compound, and
comma-separated selectors), presentation attributes, inline `style="..."`
declarations (with `!important`), numeric CSS colors plus the compact core
color keyword set, opacity, `visibility`/`display`, and `<g>` / Inkscape
layers now lower into deduplicated CADIR `Appearance`, `AppearanceBinding`,
and `PresentationLayer` records. Unprojected stroke properties, unsupported
`@` at-rules, unrecognized color names, and `url(#...)` paint servers emit
typed `svg/*` losses.

**Need.** Decide whether CADIR should gain neutral curve-width / dash-pattern
attributes or keep stroke styling as honest loss notes.

### SV-2. `<textPath>` and glyph outlines

**Question.** Should `<textPath>` elements and outlined text glyphs lower into
CADIR `TextLayout::Path` or vector curves?

**Known.** `<text>` and nested `<tspan>` runs now lower at
`DecodeDepth::Design` into `EntityForm::Text` (`SketchText`) records paired
with a construction `DefiningRole::Anchor` point, converting `font-size` and
`rotate` through `units.rs` and the active 2D transform matrix. `<textPath>`
still emits `svg/text.not-transferred`.

**Need.** Map `<textPath href="#id">` references to `TextLayout::Path` once
path-curve identity linking is defined, without embedding a font shaping
engine.

### SV-3. Clipping paths, masks, and boolean region trimming

**Question.** Should `<clipPath>` and `<mask>` geometry map to CADIR
`DrawingDefinition::Clip` or boolean-trimmed sketch regions?

**Known.** Closed compound `<path>` subpaths (and single closed primitives) are
now classified under `fill-rule` (`nonzero` winding vs `evenodd` parity) into
outer contours and inner holes with canonical orientation (outer CCW, holes
CW). `<clipPath>` and `<mask>` still emit `svg/filter.not-transferred`.

**Need.** Decide whether `<clipPath>` boundaries should map to CADIR
`DrawingDefinition::Clip` or trimmed sketch regions.
