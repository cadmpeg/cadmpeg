<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# Scalable Vector Graphics open items

### SV-1. CSS stylesheet cascade and presentation appearance transfer

**Question.** How should CSS `<style>` rules, inline `style="..."` properties,
and presentation attributes (`stroke`, `fill`, `stroke-width`, `stroke-dasharray`,
`opacity`) project into neutral CADIR `Appearance`, `PresentationLayer`, and
curve style attributes?

**Known.** SVG elements inherit paint and stroke presentation properties down
the `<g>` and `<use>` shadow tree, and `<style>` blocks select elements by
tag, class, and `id`.

**Need.** Define CSS selector precedence and inheritance rules for CADIR
appearance bindings and layer mapping, verified against synthetic multi-layer
SVG fixtures.

### SV-2. `<text>` glyph outlines and annotation projection

**Question.** Should `<text>`, `<tspan>`, and `<textPath>` elements lower into
CADIR `SketchText` / `PmiAnnotation` records?

**Known.** SVG `<text>` carries `x`, `y`, `dx`, `dy`, `rotate`, `font-family`,
`font-size`, `text-anchor`, and nested `<tspan>` text runs, while emitting
`svg/text.not-transferred` today.

**Need.** Specify anchor point calculation, font-size unit conversion, and
mapping from `<text>` runs to CADIR `SketchText` without embedding a font
shaping engine.

### SV-3. Clipping paths, masks, and boolean region trimming

**Question.** How should `<clipPath>` geometry and `fill-rule` (`nonzero` vs
`evenodd`) semantics interact with CADIR sketch profile loops and region picks?

**Known.** SVG `<clipPath>` references closed shapes or paths that restrict
rendered geometry, and compound `<path>` elements use `fill-rule` to classify
outer contours and holes.

**Need.** Define loop-nesting classification for compound `<path>` subpaths and
decide whether `<clipPath>` boundaries should map to CADIR `DrawingDefinition::Clip`
or sketch regions.
