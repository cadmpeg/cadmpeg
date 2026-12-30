<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# Intermediate Data Format (`.emn`, `.emp`) specification

The Intermediate Data Format (IDF 2.0, 3.0, and 4.0) is a plain-text ASCII exchange format for transferring printed circuit board mechanical geometry between ECAD and MCAD systems. An exchange consists of two companion file roles:

1. **Board / panel file (`.emn`):** Describes the board or panel outline, cutouts, routing and placement areas, keepouts, drilled holes, component placements, and notes (`BOARD_FILE` or `PANEL_FILE`).
2. **Library file (`.emp`):** Describes reusable electrical and mechanical component footprints and heights referenced by package name and part number (`LIBRARY_FILE`).

## 1. Lexical framing and section structure

IDF files are line-oriented ASCII text (LF, CRLF, or CR line endings; an optional UTF-8 BOM `EF BB BF` may precede the first line).

- **Comments and blank lines:** Blank lines and lines whose first non-whitespace character is `#` are ignored.
- **Record tokenization:** Fields on a line are separated by ASCII whitespace. String fields containing spaces or empty strings are enclosed in double quotes `"..."`.
- **Sections:** Each top-level section opens with a single-token marker `.SECTION_NAME` and closes with `.END_SECTION_NAME`.

## 2. `.HEADER` section and version dialects

Every IDF file begins with `.HEADER` and closes with `.END_HEADER`.

- **Record 2:** `file_type  idf_version  source_system  date  file_version`
  - `file_type`: `BOARD_FILE`, `PANEL_FILE` (IDF 3.0), or `LIBRARY_FILE`.
  - `idf_version`: `2.0`, `3.0`, or `4.0`.
  - `source_system`: Quoted or unquoted authoring system name.
  - `date`: Creation timestamp string (commonly `YYYY/MM/DD.HH:MM:SS`).
  - `file_version`: Positive integer revision counter.
- **Record 3 (board and panel files):** `board_name  units`
  - `units`: `MM` (1.0 mm), `THOU` (thousandths of an inch, 0.0254 mm), or `TNM` (tens of nanometers, 0.00001 mm).
  - Canonical `LIBRARY_FILE` headers omit Record 3 because each `.ELECTRICAL` / `.MECHANICAL` section declares its own units.

| `file_type` | `idf_version` | Dialect |
| --- | --- | --- |
| `BOARD_FILE` | `2.0` | `idf:board-2.0` |
| `BOARD_FILE` | `3.0` | `idf:board-3.0` |
| `BOARD_FILE` | `4.0` | `idf:board-4.0` |
| `PANEL_FILE` | `3.0` | `idf:panel-3.0` |
| `LIBRARY_FILE` | `2.0` | `idf:library-2.0` |
| `LIBRARY_FILE` | `3.0` | `idf:library-3.0` |
| `LIBRARY_FILE` | `4.0` | `idf:library-4.0` |
| Other version / panel combination | any | `idf:unknown` |

## 3. Outline loops and arc encoding

All planar outline sections share the same 4-field vertex record grammar:

```text
loop_label  X  Y  included_angle
```

- `loop_label`: Integer loop identifier. `0` designates the outer counterclockwise boundary; positive integers (`1`, `2`, …) designate inner clockwise cutouts or distinct loops.
- `X`, `Y`: 2D coordinates in the section or board linear units.
- `included_angle`: Signed angle in degrees for the segment entering `(X, Y)` from the preceding vertex:
  - `0.0`: Straight line segment.
  - `0 < |angle| < 360`: Circular arc (`> 0` counterclockwise, `< 0` clockwise). Given chord vector `d = P1 - P0` of length `c`, midpoint `M`, unit left normal `n`, and signed sweep `theta` in radians, radius is `R = c / (2 * |sin(theta / 2)|)` and circle center is `C = M + (c / 2) * cot(theta / 2) * n`.
  - `|angle| == 360.0`: Two-point full circle where the first vertex is the center `(cx, cy, 0)` and the second vertex is a point on the circumference `(px, py, +/-360)`.

## 4. Board and panel sections

IDF 3.0 introduces a leading `owner` record (`MCAD`, `ECAD`, or `UNOWNED`) in outline sections; IDF 2.0 omits it.

- **`.BOARD_OUTLINE` / `.PANEL_OUTLINE`:** Optional `owner`, `thickness`, then outline vertex records.
- **`.OTHER_OUTLINE`:** Optional `owner`, `outline_id  thickness  [side]`, then outline vertex records.
- **`.ROUTE_OUTLINE` / `.ROUTE_KEEPOUT`:** Optional `owner`, `routing_layers` (`TOP`, `BOTTOM`, `BOTH`, `INNER`, `ALL`), then outline vertex records.
- **`.PLACE_OUTLINE` / `.PLACE_KEEPOUT`:** Optional `owner`, `side  height`, then outline vertex records.
- **`.VIA_KEEPOUT`:** Optional `owner`, then outline vertex records.
- **`.PLACE_REGION`:** Optional `owner`, `side  group_name`, then outline vertex records.
- **`.DRILLED_HOLES`:** Per-hole records `diameter  X  Y  plating  associated_part  [hole_type  [hole_owner]]` where `plating` is `PTH` or `NPTH`.
- **`.PLACEMENT`:** Pairs of records per placed component:
  - Identity record: `package_name  part_number  refdes`
  - Pose record: `X  Y  Z_offset  rotation  side  status` (IDF 3.0 / 4.0) or `X  Y  rotation  side  status` (IDF 2.0, `Z_offset = 0`). `side` is `TOP` or `BOTTOM`; `rotation` is degrees CCW looking down from board `+Z`; `status` is `PLACED`, `UNPLACED`, `MCAD`, `ECAD`, or `FIXED`.
- **`.NOTES`:** Per-note records `X  Y  text_height  text_length  text`.

## 5. Library sections (`.emp`)

- **`.ELECTRICAL` / `.MECHANICAL`:**
  - Header record: `package_name  part_number  units  component_height`
  - Body records: Outline loop vertex records (`loop_label  X  Y  included_angle`) and optional IDF 3.0 property records (`PROP  name  value`).

## 6. Solid B-rep extrusion lowering

Positive-thickness `.BOARD_OUTLINE`, `.PANEL_OUTLINE`, and `.OTHER_OUTLINE` sections, plus positive-height `.ELECTRICAL` and `.MECHANICAL` library footprints, are lowered into closed, orientable, 2-manifold exact analytic CADIR B-rep solids (`BodyKind::Solid`) spanning `z = 0..thickness` (or `0..height`) in canonical millimeters alongside their 2D sketches:

- Top, bottom, and straight-edge side faces use exact `PlaneSurface` carriers; circular-arc side faces (convex and concave), full-circle outer boundaries, circular cutouts, and cylindrical drilled-hole bores use exact `CylinderSurface` carriers.
- Every coedge carries an exact 2D `Pcurve` (`LinePcurve` or `CirclePcurve`) referencing its owning face's support surface, with matched involutive `radial_next` twin pairs (one `Forward` and one `Reversed` coedge per edge).
- Qualifying `.DRILLED_HOLES` that lie strictly inside a board/panel outer loop and strictly clear all cutouts and other holes are incorporated as inner clockwise circular loops on the top and bottom faces connected by cylindrical bore faces.
- Zero-thickness outlines, open/degenerate/self-intersecting/overlapping loops, and non-qualifying holes remain sketch-only and emit `idf/body.extrusion-pending`.
