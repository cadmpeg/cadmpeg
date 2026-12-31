<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# Scalable Vector Graphics open items

### SV-1. CSS stylesheet cascade and presentation appearance transfer

**Question.** Should stroke width/dash patterns, pseudo-classes, sibling
combinators, and the full CSS Color 4 keyword/color-space grammar project into
CADIR?

**Known.** Bounded `<style>` rules (universal `*`, type, `.class`, `#id`,
attribute `[attr]` / `[attr="val"]` / `[attr~="val"]`, compound, descendant
`A B`, direct-child `A > B`, and comma-separated selectors), presentation
attributes, inline `style="..."` declarations (with `!important`), numeric CSS
colors (`#hex`, `rgb()`/`rgba()`, `hsl()`/`hsla()`, CSS Color 4 space-separated
`/ alpha` syntax), `currentColor` inheritance, the compact core color keyword
set, opacity, `visibility`/`display`, and `<g>` / Inkscape layers lower into
deduplicated CADIR `Appearance`, `AppearanceBinding`, and `PresentationLayer`
records. Unprojected stroke properties, unsupported `@` at-rules, sibling
combinators, pseudo-classes, unrecognized color names, and `url(#...)` paint
servers emit typed `svg/*` losses.

**Need.** Decide whether CADIR should gain neutral curve-width / dash-pattern
attributes or keep stroke styling as honest loss notes.

### SV-2. `<textPath>` and glyph outlines

**Question.** Should outlined text glyphs and multi-segment `<textPath>`
curves lower into dedicated vector geometry or richer path-offset metadata?

**Known.** `<text>` and nested `<tspan>` runs lower at `DecodeDepth::Design`
into `EntityForm::Text` (`SketchText`) records paired with a construction
`DefiningRole::Anchor` point. Resolved `<textPath href="#id">` /
`xlink:href="#id"` references (including `startOffset`, `side`, and nested
`<tspan>` runs) lower to `EntityForm::Text` with `TextLayout::Path`, reusing
in-sketch `<path>` entities or emitting a construction guide curve. Unresolved,
external, non-`<path>`, or degenerate references still emit
`svg/text.not-transferred`.

**Need.** Decide whether CADIR `TextLayout::Path` should gain an explicit
start-offset field and multi-curve chain support.

### SV-3. Clipping paths, masks, and boolean region trimming

**Question.** Should `<clipPath>` and `<mask>` geometry map to a new CADIR
sketch-clipping record or boolean-trimmed sketch regions?

**Known.** Closed compound `<path>` subpaths (and single closed primitives) are
classified under `fill-rule` (`nonzero` winding vs `evenodd` parity) into outer
contours and inner holes with canonical orientation (outer CCW, holes CW).
CADIR's existing `DrawingDefinition::Clip` (`drawings.rs`) is strictly a
rectangular `SheetSize` drawing-sheet clip window whose `items` may only
reference drawing `View`, `ProjectionGroup`, or nested `Clip` records
(`drawings.clip-item-kind`); it cannot represent arbitrary vector `<clipPath>`
boundaries, `clipPathUnits="objectBoundingBox"`, or clipped `Sketch` entities
and wire bodies. `<clipPath>`, `<mask>`, and `<filter>` therefore continue to
emit `svg/filter.not-transferred` honestly.

**Need.** Decide whether CADIR should add a planar vector clip boundary on
sketches/bodies or lower `<clipPath>` via boolean-trimmed sketch regions.
