<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# Scalable Vector Graphics (`.svg`) specification

A W3C Scalable Vector Graphics (SVG) file is a UTF-8 XML document whose root
element is `<svg>` (unprefixed or namespace-prefixed, for example `<svg:svg>`)
in the W3C SVG namespace `http://www.w3.org/2000/svg` or in no namespace.

## 1. Detection and dialects

Leading UTF-8 BOM bytes (`EF BB BF`), ASCII whitespace, XML declarations and
processing instructions (`<?...?>`), XML comments (`<!-- ... -->`), and
`<!DOCTYPE ...>` declarations (including optional internal subsets `[ ... ]`)
precede the root element. Detection accepts `<svg>` or `<prefix:svg>` when the
active namespace is `http://www.w3.org/2000/svg` (`High` confidence), when an
SVG `DOCTYPE` is present (`High`), or when no namespace is declared (`Medium`).
Foreign root elements (3DXML, QIF, IDX, STEP XML, IFC XML, HTML) and `<svg>`
roots bound to any other namespace return `No`.

| Root `version` / `DOCTYPE` | Dialect | Specification |
| --- | --- | --- |
| `version="1.0"` or `DTD SVG 1.0` | `svg:1.0` | W3C SVG 1.0 |
| `version="1.1"` or `DTD SVG 1.1` | `svg:1.1` | W3C SVG 1.1 |
| `version="1.2"` | `svg:1.2` | W3C SVG Tiny 1.2 |
| `version="2.0"`, `"2"`, or omitted without 1.0/1.1 `DOCTYPE` | `svg:2.0` | W3C SVG 2.0 |
| Other `version` attribute value | `svg:unknown` | Unrecognized (decoded as SVG 2.0) |

## 2. Physical units, `viewBox`, and coordinate convention

Absolute CSS/SVG length units convert to CADIR millimeters using exact W3C
factors:

| Unit | Millimeters |
| --- | --- |
| `mm` | `1.0` |
| `cm` | `10.0` |
| `in` | `25.4` |
| `pt` | `25.4 / 72.0` |
| `pc` | `25.4 / 6.0` |
| `Q` | `0.25` |
| `px` / unitless | `25.4 / 96.0` (96 DPI CSS reference pixel) |

When root `<svg>` specifies `viewBox="min-x min-y width height"` together with
physical `width`/`height` attributes, user units map into millimeter viewport
coordinates according to `preserveAspectRatio` (default `xMidYMid meet`). When
no physical unit scales the viewport, coordinates convert at 96 DPI and record
`svg/units.assumed`. Percentage lengths on child shapes resolve against the
current viewport width, height, or normalized diagonal `sqrt(w^2 + h^2) / sqrt(2)`.
Font- or viewport-relative CSS units (`em`, `ex`, `rem`, `ch`, `vw`, `vh`) emit
`svg/units.unresolved`.

SVG screen coordinates have `+X` right and `+Y` down. Lowering applies a Y-axis
reflection `(x, y) -> (x, -y)` to map SVG geometry onto the right-handed CADIR
XY plane (`z = 0`).

## 3. 2D transforms and `<defs>` / `<use>`

Element `transform` lists compose left to right across `matrix(a b c d e f)`,
`translate(tx [ty])`, `scale(sx [sy])`, `rotate(angle [cx cy])`, `skewX(angle)`,
and `skewY(angle)`. Under an arbitrary invertible 2D affine transform, circles,
ellipses, and elliptical arcs lower to exact orthogonalized circles, circular
arcs, or ellipses via 2x2 singular-value axis extraction, preserving CADIR's
counterclockwise parameter orientation and recording `BoundaryUse.reversed` on
closed loops when orientation reverses.

Elements with `id` or `xml:id` are indexed before traversal. `<defs>` and
unreferenced `<symbol>` subtrees emit no direct geometry. `<use href="#id">`
and `<use xlink:href="#id">` expand the referenced element under the composed
transform plus `translate(x, y)`, applying `<symbol viewBox>` /
`preserveAspectRatio` scaling (`xMin/xMid/xMax` x `YMin/YMid/YMax` with
`meet`, `slice`, or `none`) and `<use width height>` overrides when targeting
`<symbol>` or nested `<svg>` elements. Nested `<svg>` elements compute their
own viewport transform and percentage unit context (defaulting omitted
`width`/`height` to the parent viewport). Expansion is guarded by an
active-ancestor cycle stack (`svg/use.cycle-detected`), maximum nesting depth,
and total expansion budget (`svg/use.expansion-capped`).

## 4. Geometry primitives and path grammar

Supported geometry elements:

- `<line>` — open line segment.
- `<rect>` — closed 4-edge loop, or closed loop of up to 4 straight edges and 4
  quarter-ellipse/quarter-circle corner arcs when `rx`/`ry > 0` (clamped to
  `width/2`, `height/2`).
- `<circle>` and `<ellipse>` — closed single-curve circle or ellipse loop.
- `<polyline>` — open sequence of line segments.
- `<polygon>` — closed polygon loop.
- `<path d="...">` — full W3C path data grammar (`M/m`, `L/l`, `H/h`, `V/v`,
  `C/c`, `S/s`, `Q/q`, `T/t`, `A/a`, `Z/z`), including implicit repeated
  commands, packed numeric literals, single-character arc flags (`0`/`1`),
  smooth control-point reflection, and W3C Appendix F.6 endpoint-to-center
  elliptical arc conversion. Quadratic and cubic Bezier segments lower as exact
  clamped degree-2 and degree-3 NURBS curves.

## 5. Styling, layers, text, and loop classification

- Bounded CSS `<style>` sheets support universal (`*`), element type (`path`,
  `rect`, `circle`, `line`, `g`, `text`), class (`.cls`), ID (`#id`),
  attribute (`[attr]`, `[attr="val"]`, `[attr~="val"]`), compound
  (`path.cls[attr]`), descendant (`A B`), direct-child (`A > B`), and
  comma-separated selectors (quote- and bracket-aware), plus `/* ... */`
  comments. Unsupported `@` at-rules, pseudo-classes, and sibling combinators
  are skipped under explicit resource caps and reported via
  `svg/style.not-transferred`.
- Cascade precedence resolves from lowest to highest: inherited ancestor
  properties, presentation attributes, `<style>` rules sorted by specificity
  `(ids, classes + attrs, tags)` and source order, and inline `style="..."`
  declarations (respecting `!important`).
- Numeric CSS colors (`#rgb`, `#rgba`, `#rrggbb`, `#rrggbbaa`, `rgb(...)`,
  `rgba(...)`, `hsl(...)`, `hsla(...)`, including CSS Color 4 space-separated
  `/ alpha` syntax and angle units `deg`/`rad`/`grad`/`turn`), `none`,
  `transparent`, `currentColor` (resolved against inherited `color`), and the
  compact core set of basic color names lower into deduplicated CADIR
  `Appearance` / `AppearanceBinding` records combined with opacity.
  Unrecognized color keywords emit `svg/style.not-transferred` and `url(#...)`
  paint servers emit `svg/paint-server.not-transferred`.
- `<g>` elements carrying `inkscape:groupmode="layer"`, `inkscape:label`, or
  `id` lower into CADIR `PresentationLayer` records with nested `parent` links.
  `display="none"` suppresses child geometry while recording `visible = false`
  on layer groups; `visibility="hidden"` lowers geometry with `visible = false`
  on layers and appearance bindings.
- `<text>` and nested `<tspan>` runs lower at `DecodeDepth::Design` into
  `EntityForm::Text` (`SketchText`) records paired with a construction
  `DefiningRole::Anchor` point, carrying concatenated content, primary
  `font-family`, transformed millimeter `font-size`, rotation angle, and
  `text-anchor` alignment.
- `<textPath href="#id">` / `xlink:href="#id"` (including `startOffset` in `%`
  or length units, `side="left"|"right"`, and nested `<tspan>` children)
  resolves the target `<path>` element, reuses its sketch curve entity when
  already emitted in the same sketch or emits a construction guide curve in
  that sketch, and lowers into `EntityForm::Text` with `TextLayout::Path`.
  Missing, external, non-`<path>`, or degenerate references continue to emit
  `svg/text.not-transferred`.
- Closed compound `<path>` subpaths (and single closed primitives) are
  classified under the active `fill-rule` (`nonzero` winding vs `evenodd`
  parity) into outer contours and inner holes and oriented canonically (outer
  CCW, holes CW via `BoundaryUse.reversed`). An outline in which curves pass
  through each other keeps its loops and its `fill-rule` roles and charges
  `svg/outline.crosses-itself`. Unapplied `<clipPath>`, `<mask>`,
  and `<filter>` constructs continue to emit `svg/filter.not-transferred`
  because CADIR `DrawingDefinition::Clip` models rectangular sheet windows for
  drawing views rather than arbitrary vector clip boundaries on sketches.

## 6. CADIR lowering and losses

- At `DecodeDepth::Geometry` and `DecodeDepth::Design`, each geometry-bearing
  group lowers to a `BodyKind::Wire` body on the XY plane (`z = 0`) owned by
  the root `ProductDefinition`, with deduplicated `Appearance` /
  `AppearanceBinding` and `PresentationLayer` records in `ir.model`.
- At `DecodeDepth::Design`, the document also emits a `DesignScope`, nested
  group `Container`s for `<g>` elements, planar `Sketch` features on the XY
  plane, `SketchEntity<Planar>` curves and `EntityForm::Text` records, and
  canonically oriented `SketchLoop::Boundary` records for closed shapes and
  `Z`/`z`-closed path subpaths.
- Unprojected styling properties (such as `stroke-width`, `stroke-dasharray`,
  or unrecognized color names), paint servers (gradients, patterns),
  filters/clips/masks/markers, `<textPath>`, raster `<image>`/`<foreignObject>`,
  and `<script>`/SMIL animations emit explicit typed `svg/*` losses.
