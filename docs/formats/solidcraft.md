# SolidCraft designs

A SolidCraft design is a parametric document: a feature timeline, parameters,
sketches, components, and presentation data. Its file is a plain JSON
document or a ZIP container. The extensions are `.sc` and `.solidcraft`; the
extension does not select the encoding.

Open items are in [`solidcraft-open-items.md`](solidcraft-open-items.md).

## 1. Encoding

A file that starts with the ZIP local file header signature `50 4b 03 04` is
a container (section 2). Any other file is a plain JSON document (section 3)
in UTF-8, with an optional byte order mark.

## 2. Container

The container is a ZIP archive without ZIP64 records and on one disk. Member
names are unique, nonempty, use `/` as the separator, and have no empty, `.`,
or `..` component. Each member is stored or Deflate-compressed. Member order
carries no meaning.

| Member | Content |
| --- | --- |
| `container.json` | The container marker. |
| `document.json` | The design document (section 3), with its payloads moved to blobs. |
| `drawing.json` | The drawing document of a drawing container. |
| `blobs/<digest>.<extension>` | One payload. |
| `cache/model.json`, `cache/bodies.bin` | The model cache: the evaluated model of the document. |
| `cache/preview.json`, `cache/preview.bin` | A display mesh of the evaluated model. |
| `cache/thumbnail.json`, `cache/thumbnail.png` | A 240 × 150 picture of the model and its key. |
| `plugins/<key>` | The data of one application plugin, as bytes. |
| `provenance/log.cbor` | The signed save log. |

### 2.1 Marker

`container.json` is one JSON object.

| Marker | Meaning |
| --- | --- |
| `{"format":"solidcraft-container/1"}` | A design container, version 1. |
| `{"format":"solvecraft-container/1"}` | A design container, version 1, with the draft marker. |
| `{"format":"solidcraft-container/1","content":"drawing"}` | A drawing container, version 1. |

Any other marker comes from a later container version. A marker whose data does
not expand leaves the version unknown; the decoder still reads the other members.

### 2.2 Blobs

A blob name is `blobs/`, the lowercase hexadecimal SHA-256 of the expanded
payload (64 digits), `.`, and an extension:

| Extension | Payload | Referencing member |
| --- | --- | --- |
| `step` | STEP Part 21 text | `step_blob` of an `import` feature |
| `mesh` | Triangle mesh | `mesh_blob` of a mesh of a `mesh_import` feature |
| `png`, `jpeg` | Image | `image_blob` of a canvas |
| `points` | Point cloud | `points_blob` of a point cloud |
| `hdr` | Radiance HDR image | `hdr_blob` of a render resource |
| `texture` | Render texture | `texture_blob` of a render texture resource |

The container holds one member for each distinct name. A referencing record
keeps its other members and holds an empty value in place of the moved
payload: `step` is `""` beside `step_blob`; `positions`, `triangles`, and
`corner_normals` are `[]` beside `mesh_blob`; `data` is `""` beside
`image_blob`, `hdr_blob`, and `texture_blob`; `points` and `colors` are `""`
beside `points_blob`.

### 2.3 Caches

The cache members are keyed to the SHA-256 of the exact `document.json`
bytes. A cache is redundant: the document alone defines the design.

### 2.4 Model cache

`cache/model.json` is the manifest of the model cache, and
`cache/bodies.bin` is its payload. The manifest is one JSON object:

| Key | Value |
| --- | --- |
| `format` | `solidcraft-model-cache/10`, `/11`, `/12` or `/13`, and then zero or more of `+rib-draft`, `+rib-draft-2`, `+rib-new-body` and `+own-distances`. |
| `document` | The SHA-256 of `document.json`, lowercase hexadecimal. |
| `payload` | The SHA-256 of `cache/bodies.bin`, as the member holds it. |
| `unpacked` | The length of the payload after it is unpacked. Formats 12 and 13 have it, and formats 10 and 11 do not. |
| `slices` | `[offset, length]` pairs. They are contiguous and cover the payload, after it is unpacked when the format packs it. |
| `bodies` | One entry per model body: `[slice]`, or `[slice, share, matrix]` when the body shares a display mesh with a repeated part. `slice` holds the body's own geometry already at its placed coordinates; `share` indexes `shares` and `matrix` holds 16 finite column-major numbers placing that shared display mesh onto this body. |
| `shares` | The slice index of each shared display part. |
| `model` | The evaluation records. |

Formats 11 and 13 are formats 10 and 12 for a model that has a rib or a web
with an inclined wall. A name after the format tells that the `model` records
hold records of that name. The bodies have the same form in each format.

A packed payload is the length of the copies (eight bytes, little-endian),
the copies, and the plain bytes. A copy is three numbers: the count of the
plain bytes before it, the count of the bytes that it repeats, and the
distance back from the end of the data to the first of those bytes. A copy
can repeat bytes that it writes. Each number is in groups of seven bits, the
lowest group first, and the high bit of a byte is set when another group
follows. The plain bytes after the last copy end the data. The reader refuses
a payload that does not unpack to exactly the `unpacked` length.

The `model` records hold `features` (each with `id`, `skipped`, and the
index of its `state`), `states` (each with its model bodies as runs of
`[first, count]`), and `model_bodies` (each with its `body` entry, its
persistent `key`, its `name`, and its `component`). The final state is the
state of the last feature whose `skipped` is false. Persistent face names
from each model body's `names.faces` list (when its length matches the
body's face count) that parse as neutral topological names enter
`design.names` for the final state and evaluation `delta.names` for earlier
states, provided every referenced feature exists in that state. At design
depth, earlier states of non-stateless features decode as evaluations chained
back from the final state up to the session state-chain depth limit; states
beyond that limit, or states at model depth, stay in the retained cache
(`solidcraft/cache.model-undecoded`). A manifest whose `document` is not the
digest of the `document.json` that the container holds belongs to another
document.

A slice that starts with `SCBREP05` is a native B-rep body. One tagged
value follows the eight signature bytes:

| Tag | Value |
| --- | --- |
| 0, 1, 2 | null, false, true |
| 3, 4 | signed, unsigned 64-bit integer, little-endian |
| 5 | binary64, little-endian, finite |
| 6 | UTF-8 string: 32-bit little-endian length, then the bytes |
| 7 | array: 32-bit little-endian count, then the values |
| 8 | object: 32-bit little-endian count, then each key as a string without its tag, and its value |

Object keys are in strictly increasing byte order. A slice holds at most
20,000,000 values, nests at most 48 deep, holds at most 1,000,000 entries
per collection and 1 MiB per string, and has no bytes after its value. The
value is `{metadata, runtime, solid}`. `solid` is B-rep schema 4 or 5
(SolidCraft `docs/native-brep.md`): regions, shells, faces with their
surface and loops, edges with their curve, interval, and uses, and
vertices, all in millimetres and radians. A face or an edge can carry
`nurbs`, the NURBS form whose parameters its domain, pcurves, and interval
use. On a cylindrical or conical face that carries `nurbs`, rulings (lines or
two-point degree-1 splines) and coaxial circular edges project onto the
analytic cylinder or cone `(u, v)` as linear derived pcurves; non-coaxial
ellipses on a circular cylinder project as exact polar harmonic pcurves when
their departure and sampled surface residual lie within tolerance; and
positive-weight spline or rational-spline edges that lie on the cylinder or
cone project as exact polar NURBS pcurves, splitting at half-turn seam
crossings into an ordered chain of seam-free polar NURBS pieces when needed.
Other edges omit their pcurves (`solidcraft/geometry.pcurve-omitted`). Loops are stored
about the surface's natural normal; an oriented face with `forward` false uses
the face reversed.

A slice that starts with `SCMESH01` is a mesh body: a 32-bit little-endian
header length, the JSON header (`positions`, `triangles`,
`corner_normals`, `color`, `paint`), each position as three binary64, each
triangle as three 32-bit indices, and, when `corner_normals` is not zero,
nine binary64 of corner normals per triangle.

## 3. Document

The design document is one JSON object.

### 3.1 Format

`format` is `solidcraft/N` or `solvecraft/N`, with `N` a nonzero decimal
format number. A document without `format` has format 1. Each format number
adds changes to the previous one; the newest released format is 110. The
generator writes format 110, and format 87 on request. A design that comes
from a document of a format from 88 to 109 keeps that format in the format
110 target, through another format too, because the names of its faces and
edges have the meaning of that format.

`format_pending` is an optional array of change names. A nonempty list names
changes after format `N` that the writing build applied.

### 3.2 Members

| Member | Content |
| --- | --- |
| `name` | The design name. |
| `units` | The length unit, `mm` by default. |
| `params` | The parameter table: records with `name`, `expr`, `unit`, and `model`. |
| `features` | The feature timeline, in order. Each record has `id`, `name`, `suppressed`, and a `type` tag. CADIR decision: the first record with an `id` keeps it, and `solidcraft/history.features-undecoded` names each later record that repeats it. |
| `next_id` | An identifier counter. Readers compute it from the records. |
| `next_component_color_index` | A color-index counter for new components. Readers compute it from the component records. |
| `reserved_body_names` | Body names reserved from implicit `BodyN` numbering. Explicit `body_names` remain allowed, and the section stays retained for rewrites. |
| `timeline_groups` | Display groupings of timeline feature ids; contiguous unparented non-crossing groups decode as timeline folders. |
| `links` | The linked designs, by component id. `path` names each design file. |

Other top-level members hold the components, occurrences, assembly, rules,
configurations, canvases, point clouds, materials, appearances, views, notes,
render settings, and application data. Each member that is empty is absent.

### 3.3 Expressions

A length or an angle is a number or an expression string over the
parameters: `2 * width + 5 mm`, `angle / 2`, `atan2(h; w)`. The units are
`mm`, `cm`, `m`, `um`, `in`, `inch`, `ft`, `yd`, `km`, `mil`, `nm`, `deg`,
and `rad`; `°`, `"`, and `'` are degrees, inches, and feet. A unitless operand
of `+` or `-` takes the other operand's unit, and a unitless result takes
the expected unit: millimetres for a length, degrees for an angle. Function
arguments are separated by `;`, and a comma outside a call is a decimal
separator. `%` is the remainder, and two operands side by side multiply
(`2 width`). A leading `=` marks a formula and is not part of it, and a
definition `name = expression` is worth its expression. A parameter's value
is its `expr` in its `unit`; a `model` parameter was made by a dimension or a
feature. CADIR decision: a compound expression over parameters in a field of
a feature or of a joint coupling is a parameter that the feature owns.

### 3.4 Sketches

A `sketch` feature has a `plane` and a `sketch` record. A plane is a named
origin plane (`XY` with normal +Z; `XZ` with x +X, y −Z, and normal +Y; `YZ`
with x +Y, y +Z, and normal +X), a `custom` frame (`origin`, `x_dir`,
`y_dir`), a `placed` frame whose origin is length expressions, an `offset`
of another plane along its normal, a `flipped` plane, a `face` plane (with
the frame it had when it was picked, in `plane`), or a `construction`
plane feature. A sketch point `(u, v)` is `origin + u x + v y`, and the
sketch normal is x × y.

The sketch record lists `points` (`id`, `pos`, `fixed`) and `curves` that
index them: a `line` from `a` to `b`, a `circle` of centre `c` and radius
`r`, an `arc` counterclockwise about `c` from `a` to `b`, an `ellipse` of
centre `c`, major-axis end `m`, and minor radius `r`, a `spline` through
`pts`, and a `conic`. A `spline` without `control` is the natural cubic
interpolant of `pts` in the chord-length parameter: its second derivative
vanishes at both ends, and each span is a cubic Bézier piece. With
`control`, the spline is the clamped uniform B-spline of `degree` over
`pts`. A line marked `infinite` has no ends: it passes through its two
points, and the decoder keeps such a point only where another curve or a
constraint refers to it. A curve marked `fixed` is locked in place, and so is
a point whose `fixed` is true. A curve marked `construction`, `centerline`, or
`infinite` bounds no profile. The distance from `c` to `a` is the radius of an
`arc`. CADIR decision: an arc whose `b` is more than 1e-5 mm off that circle has
no sketch entity.

Writer decision: the record states no derivation of a sketch curve from model
geometry. The writer writes a derived curve that has a solved curve (a
projection, a copy, an intersection, a silhouette, or an offset) as an ordinary
curve at its solved place, with `fixed` on the curve and on each of its points.
A derived point becomes a `fixed` point. `solidcraft/writer.sketch-curve-baked`
names the sketch, the number of these curves and points, and each link that is
not written. `fixed` on a circle also holds its radius. The
writer assumes the same for an arc and an ellipse. A derived curve without a solved curve has no record, and
the writer refuses the sketch.

### 3.5 Operations

An `extrude` sweeps the profiles of its `sketch` along the sketch normal.
A `profiles` record of type `curves` selects a single-curve loop as its
sketch entity, or resolves multi-curve loops (with optional `sides` entries)
to unique non-pinched, non-doubled sketch regions, ignoring unselected line
segments that duplicate the endpoints of a selected line segment.
Its `extent` has a `distance`, a `direction` (`positive`, `negative`, or
`symmetric`), and optionally `distance2` (the other side), `start_offset`,
`through_all`, `through_all2` (the other side), `to`, and `from`.
An extent with `to2`, `to_offset2`, or `symmetric_offset` stays a native
operation. A symmetric distance is the travel to each
side under the `legacy_per_side` convention, and the total travel under
`total_distance`. A negative distance reverses the side. The `start_offset`
is along the sketch normal, whatever the `direction`. A `taper` slopes the
sides from the plane of the start offset, where the section equals the
profile. A positive angle widens the outer loop and narrows the holes away
from that plane. A symmetric extrude tapers both halves. With `distance2`,
`taper` slopes the first side and `taper2` the second, which takes `taper`
where `taper2` is absent. An optional `corner` names the rule for a sharp
corner that the taper opens.

A `revolve` turns the profiles of its `sketch` about its `axis` (a
`sketch_axis` `x` or `y`, a `world` axis, a `sketch_line`, a free `line` with
an `origin` and a `dir`, a model edge, or a construction axis) by `angle`,
with `angle2` on the other side or split evenly when `symmetric`. The sweep
leaves the profile toward the sketch normal: the rotation axis is the axis or
its reverse, whichever turns the profile's centre toward the normal. Only the
curves that bound the chosen profiles count for this centre. The decoder keeps
the axis where the centre lies on it. A negative `angle` without `angle2`
turns the profile against the normal. CADIR decision: an angle within 1e-9 rad
of a full turn is a full turn. CADIR decision: where the writer has no form
for the source of an axis (a model edge, a datum axis, more than one input, an
input that the decoder did not read, or a sketch curve that it does not
write), it states the resolved axis as a free `line`, and
`solidcraft/writer.revolve-axis-baked` names each link that is not written.
Without a resolved axis, or with an axis for each configuration, the writer
refuses such a revolve.

A `box` has a `corner`, a `length`, a `width`, and a `height` along x, y,
and z, centred on the corner when `centred`. A `cylinder` and a `cone`
stand on `base` along `axis` with a `radius` (and a `top_radius`) and a
`height`. A `sphere` has a `center` and a `radius`, and a `torus` a
`center`, a `major`, and a `minor` radius about +Z. The `operation` of each
is `new_body`, `join`, `cut`, or `intersect`. `targets`, or the older
`participants`, names the bodies on which an operation other than `new_body`
acts, and `["*"]` names none. CADIR decision: a list with a name that no earlier
feature makes keeps its names as native text, and
`solidcraft/history.selection-unread` counts it.

A pick is a model point that snaps to the nearest edge or face on each
evaluation. A `fillet` rounds the `edges` it picks by `radius` (a chord
width when its `style` is `chord`); a `chamfer` cuts them by `distance`
and `distance2` or `angle`. `edge_names` and `face_names` hold the
persistent names of the picked topology, one for each pick. CADIR decision:
a pick whose name reads is the named face, or the edge between the two faces
of its name. A face name of the form `<body_name>:face:<n>` reads as a
generated face of the unique unsplit maker feature of `<body_name>` with no
role and discriminator `n`. An operand with a name that does not read keeps its picks and
names as native text, and `solidcraft/history.selection-unread` counts it.
A `shell` opens the `faces` it
picks and leaves a wall of `thickness` `inside`, `outside`, or `both`. An
`offset_face` moves the picked faces along their normals by `distance`.

A `move` translates its `bodies` by `translate` and turns them by `angle`
about `rotate_axis` through `origin`, or copies them when `copy`. A
`remove` deletes its `bodies`. A `combine` joins, cuts, or intersects its
`tools` into its `target`. A `scale` scales its `bodies` about `origin` by
`factor`, or by `factors` per axis.

A `hole` cuts a bore of `diameter` and `depth` at `position` along
`direction`. The `hole` record gives its `type`: `simple`, `drilled`,
`counterbore` (`cb_diameter`, `cb_depth`), or `countersink` (`cs_diameter`,
`cs_angle`). A `tip_angle` adds a drill point below the bore of each type.
`face_names` names the face on which the hole starts, and `body` the body
that it cuts. A `body` that does not read stays as native text. A hole does not
keep a face name that does not read: it then states no start face.
`solidcraft/history.selection-unread` counts both. A thread `designation` of `M`
and a size is metric. A hole with another field stays
a native operation.

A `pattern` repeats its `features`, or its `bodies`: `rectangular` along
`dir1` and `dir2` by `count` and `spacing`, `circular` about `axis` through
`origin` over a total `angle` (a full turn spreads the copies evenly), or
along a sketch `path`. The `spacing` is the step between two copies. In a
rectangular pattern whose `distance1` or `distance2` is `count_extent`, the
`extent1` or `extent2` is the length of the whole run instead, and the
`spacing` of a path pattern with a true `extent` is also the whole length. An
`alignment` of `right` places the copies along
the direction, `left` against it, and `center` alternately on both sides;
`reversed` turns the direction round. With `center`, the decoder reads the count
of a rectangular run as the copies on each side, and the count of a circular
pattern as all copies. Explicit `body_names` on a `pattern`, `mirror`, or copy
`move` register that feature as the maker of those named copies without
resuming implicit `BodyN` numbering. A `mirror` reflects its `features` or `bodies` in its
`plane`. A `sweep` moves a profile of its `sketch` along the `path` curves of `path_sketch`; a `loft` blends the profiles of
its `sections`. A `coil` sweeps a `circular` or `square` section of
`section_size` along a helix of `diameter`, `pitch`, and `turns` about
`axis` from `base`, right-handed unless `clockwise`. A `construction_axis` of
definition `two_planes` intersects two resolvable planes along the unit cross
product `n_a × n_b` of their normals through the intersection point nearest
the origin, decoding as a neutral datum axis. A `sheet_contour` sweeps an open
chain of sketch `curves` by a positive `distance`, with optional `thickness`
and `bend_radius`, decoding as a neutral sheet-metal contour flange.

A `cell_grid` repeats cells inside the closed `profiles` of its `sketch`,
with an inner loop as a keep-out. `shape` is `hexagon`, `square`, `triangle`,
`circle`, `polygon` (of `sides`), or `voronoi` (with a `seed`, an
`irregularity`, and a `corner_radius`). `size` is the diameter of the
inscribed circle, or the side of a square. `web` is the wall between cells,
and `dot_grid` the lattice of circles and polygons, `hexagonal` or `square`.
A `cell_sketch` takes the place of `shape` and is repeated at `pitch_x` and
`pitch_y`. `clip` is `snap` (the default, moved inward by `snap_inset` lattice
lines), `whole`, or `free`, and `keepout_clip` is the same for the keep-outs.
`mode` is `cut` or `raised`. `depth`, `direction`, and `through_all` are those
of an extrude. A `living_hinge` cuts rows of slots of `slot_length` and
`slot_width`, `bridge` apart in a row and `row_spacing` between rows, and its
`clip` is `run_out` (the default), `shorten`, or `whole`. A `finger_joint`
cuts its two `bodies` along their intersection into `count` fingers. A
`tab_slot` adds tabs to the bodies of `tab_plates` and cuts slots in those of
`slot_plates`. Its `relief` is `dogbone` or `tbone` for a cutter of
`bit_diameter`. These decode as `CellField`, `LivingHinge`, and `PlateJoint`
operations. Every
model parameter that a feature made is listed in its `param_names`.

### 3.6 Sketch constraints

The `constraints` of a sketch record refer to points by index (`p`, `q`) and
to curves by index (`l`, `c`, `a`, `b`). Geometric constraints are
`coincident`, `point_on_curve`, `horizontal`, `vertical`,
`horizontal_points`, `vertical_points`, `parallel`, `perpendicular`,
`collinear`, `tangent`, `equal`, `concentric`, `midpoint`, `symmetric`,
`fix`, and `smooth` (curvature continuity). A dimension has a `value` in
millimetres or radians and, when it drives one, the `param` that holds it:
`distance`, `distance_x`, `distance_y`, `point_line_distance`, `length`,
`line_angle` (from sketch +X), `angle` (counterclockwise from `a` to `b`,
plus a half turn when `flip`), `radius`, `diameter`, and the circle, slot,
arc, and offset dimensions. A `driven` dimension measures and does not
constrain. The decoder reads a positive `distance_x` or `distance_y` from the
lower point to the upper one, and a negative one as the difference from `p` to
`q`. Two curves that index one point share it, and two points at one
place are not joined: only a `coincident` constraint keeps them together.

Writer decision: a CADIR angle that states no sector can be the angle of any of
the four sectors of its two lines. The writer takes the sector that the saved
lines have. It states that sector of two lines with the order of `a` and `b` and
with `flip`, and that sector of a line and a sketch axis with the value of
`line_angle`. An angle that agrees with no sector of the saved lines to 0.001
radians is left out, and `solidcraft/writer.sketch-relation-omitted` names it.

A constraint between operands that are all fixed moves nothing. SolidCraft
accepts it where the stored geometry meets it, and reports the sketch as failed
where the geometry misses it by a small distance, such as 0.0001 mm. Writer
decision: in a sketch with a derived curve, the writer leaves out such a
geometric constraint. It writes such a dimension as a `driven` dimension without
its `param`. The sketch origin, a curve whose points are all
fixed and that has no radius of its own, and an entity that the source fixes are
also fixed operands. `solidcraft/writer.sketch-relation-omitted` names these
relations. A relation with one or more free operands is written as in another
sketch.

### 3.7 Components and joints

The design is its root component, id 0. A `component` has an `id`, a `name`,
and a `parent`, and is authored in its own frame. The design does not say
whether a component is a part or an assembly, so its product definition has
no kind. A feature, a sketch, and a model body belong to the component named
by their `component` (0 when it is absent). An `occurrence` places a
component inside the component its `parent` names: its `transform` is a
column-major 4×4 matrix `m[column][row]` with the translation in `m[3]`. The
last entry of each column is 0, 0, 0, and 1. An occurrence whose `transform`
is absent or has another form states no placement. An occurrence whose
`component` or `parent` the document does not hold, or whose component would
contain itself, is not placed (`solidcraft/assembly.occurrence-unplaced`).
The geometry of an occurrence stays in the component's frame, so two
occurrences of one component share its bodies. A `grounded` occurrence does
not move. The `assembly` section holds the `joints` and the records of
[section 3.15](#315-links-motion-and-contact).

A joint mates the frame `a` of one occurrence to the frame `b` of another. A
snap names a frame: `frame` (an `origin`, a `z` axis, and an `x` axis),
`point` (a point with an optional `z`, default +Z, and `x`), or `axis` (a
`construction` axis of the occurrence's component referenced by `feature` id or
by unique `name`, with an optional `x` direction). Frames of the
other snaps (`face_center`, `circle_center`, `edge`, and the plane snaps)
come from the model. By default the two z axes oppose, as two faces meet;
`flip` makes them agree. `offset_xy`, `offset` and `angle` place the frame of
`b` in the frame of `a`. With `A` and `B` the two frames,
`B = A * T(x, y, offset) * Rz(angle) * F`, where `F` is the half turn about x,
or no turn with `flip`. Where both snaps name a datum plane or axis, `F` is no
turn, or the half turn with `flip`. `values` hold the current degrees of
freedom (an angle for `revolute`, a distance for `slider`, an angle and a
distance for `cylindrical`). They move `b` about and along the z axis of `a`,
start from `offset` and `angle`, and do not include them. `limits` hold one
range of two ends, or `null`, for each value. The ends bound the value, so they
too start from `offset` and `angle`, and they can stand in either order.

CADIR decision: the offset of a joint is `offset_xy`, `offset` and `angle` as
stored, with or without `flip`. A CADIR limit is measured from where the two
frames meet, so it is the stored range plus `offset` for a distance and plus
`angle` for an angle. The values are the native options `angle` and `distance`,
as stored. A limit with one side has no record, and neither has a limit of a
motion that the joint does not leave. The writer states the joint without such
a limit, and reports a joint option or limit without a record with
`solidcraft/writer.joint-option-omitted`. A joint that states no sense is written in the sense in which the
placed frames lie.

CADIR decision: a joint names an occurrence and not its copy, so a joint on an
occurrence inside a component that is placed several times is stated on the
first placement of that component, and
`solidcraft/assembly.joint-copy-assumed` counts it. A limit that is not two
numbers does not transfer, and `solidcraft/assembly.joint-limits-unread` counts
its joint.

CADIR decision: `identification_color_index` of a component selects the
colour that tells the component from the others. It is an attribute of the
product definition and no property of its bill of materials.

The cache names every face of a model body in `names[k].faces`, in face
order; the model body's `names` is the index `k`.

### 3.8 Appearances

`appearances.bodies` maps a body name to a look: `name`, `color` as
eight-bit RGB, `opacity`, and optional physically based parameters.
`appearances.faces` lists face looks: the `body`, a `point` on the face, the
face's persistent `name`, and the `look`. The model cache's `names` records
list each body's face names in face order.

`opacity` is in `[0, 1]`. CADIR decision: a look whose `opacity` is outside
that interval or is not a number keeps its colour and is read as opaque, and
`solidcraft/appearance.opacity-unread` names it. Each numeric field of `pbr`
is a property of the appearance. Another field stays in the retained section,
and `solidcraft/appearance.parameter-unread` names it. A look whose body or
face the decode does not hold, or whose `color` does not read, also stays there, and
`solidcraft/appearance.look-unplaced` names it. The writer states the look of
a face by the persistent name of the face. It omits the look of a body or face
that no written feature names, and reports
`solidcraft/writer.look-omitted`.

A feature with the operation `new_body` can make several bodies, and a feature
that changes a body, for example a cut, can leave it in several pieces. The
writer counts one body for each `new_body` and each body that an import states,
without the tools that a `combine` consumes and the bodies that a `remove`
deletes. Suppressed and rolled-back features do not count. Where the design has
more bodies to write than the writer counts, and a look or a record of a
feature refers to a body by its name, the writer reports
`solidcraft/writer.body-name-assumed`. The bodies to write are those of the
written components that a feature makes. The names that an import states are
certain and cause no report where no other feature changes a body and no
`new_body` comes before the import; suppressed features do not count there. The
writer counts no copy that a pattern or a move makes, and gives no such report
where it writes one before the rollback position. A part beside an external
document that no occurrence places is an exception: the writer gives the report
where another feature, or a pattern that joins its instances, can also make
bodies that it does not count. It reports
`solidcraft/writer.feature-bodies-assumed` for such a part, where a feature can
make the bodies that the writer does not count. The count for this report
includes a rolled-back `new_body`.

### 3.9 Presentation and application data

`materials` maps a body name to a material name, and `user_materials` lists
the user's materials with a `density` in g/cm³ and an `appearance`. `visibility`
lists the `hidden_bodies` by name and the `hidden_occurrences` by path of
occurrence ids, with other hidden and shown sets. The writer lists a hidden
body in `hidden_bodies`; where no written feature names the body, it reports
`solidcraft/writer.look-omitted`. CADIR decision: the
writer does not state a hidden state where a step of its path has no record or
is not resolved. It reports `solidcraft/writer.hidden-occurrence-omitted`, except
where a suppressed occurrence, or one inside a component that only suppressed
occurrences reach, gives the state. A named view is an orbit
camera: its eye is `target` moved back by `distance` along `(-sin yaw cos
pitch, -cos yaw cos pitch, sin pitch)`, and an `fov` of 0 is orthographic,
with an image height of 0.8 times `distance`. `roll` turns the image about the
line of sight. `up` is `z` or `y`, and a `frame` of a `front` and a `top`
direction takes its place. `named_views` lists the views, and `home_view` is
the one that the design returns to. `saved_sections` lists sections, each with
a `name`, up to six `planes`, and a `hatch`. A plane has an `origin`, a
`normal` that points to the hidden side, a `hidden` switch that turns the
plane off, and a `slice` thickness. Each view and section is a `SavedView`. A
record that states no camera and no section that reads stays in the retained
section, and `solidcraft/document.view-undecoded` names it. CADIR decision: the
writer states each camera with `up` `z` and no `frame`, which is the same
camera.

A `physical_card` of a user material is its data sheet: a `schema_version`, a
`designation`, a `family`, `sources`, and `properties`. A property has its
`data` (one of 21 kinds, tagged by `kind`), its `conditions`, a `basis`, and
the `source_id` of its source. Values are in SI units. It decodes as the
`data` of the physical material, densities in kg/mm³ and thicknesses in
millimetres. A part that does not read stays in the retained section, and
`solidcraft/appearance.material-data-undecoded` names it.

The sections `metadata`, `plugin_data`, `render`, `favorites`,
`browser_groups`, `browser_order`, `plastic`,
`sheet`, `parts`, `text_params`, `param_comments`, `print_faces`,
`body_components`, `body_offsets`,
`deleted_feature_names`, `notes`, `canvases`, and `point_clouds`
are application data that a rewrite keeps as the section. Unrepresented
`timeline_groups` entries (empty, parented, non-contiguous, or crossing)
stay in the retained `timeline_groups` section. A `reserved_body_names` value
that is not a list of strings stays in the retained `reserved_body_names`
section. When a design carries no model cache, readable `appearances.bodies`
entries still decode as `Appearance` records with unresolved
`AppearanceBinding` targets carrying `source_entity_id`; they remain in the
retained `appearances` section and are still reported by
`solidcraft/appearance.look-unplaced`.

A note is `{id, anchor, text, hidden}`: its text callout anchors at a design
point. A canvas is a reference image placed on a plane: its bytes are the
member `image_blob` of a container or the base64 `data` of plain JSON, and
`plane`, `center`, `width`, `angle`, `opacity`, `flip`, `locked`, and
`component` place it. A point cloud keeps its points as the blob
`points_blob` of a container (plain JSON: base64 `points` and `colors`) in
`SCPNTS01` form: the magic, the point count and a colour flag as u64
little-endian words, then x, y, z per point as f32 and, when flagged, r, g, b
per point as bytes. The points are millimetres from the cloud's `origin`,
and its `transform`, a 4 by 4 row-major matrix, moves them into the design.
A cloud whose `transform` is not affine is not decoded. Colours that are not
three bytes for each point are left out.

### 3.10 Earlier formats

A design of an earlier format reads through one upgrade step for each format
it passes. Most steps add a field that older designs leave at its default.
The steps that change what a reader sees are: format 3, the appearances of a
body are looks, not bare colours; format 4, a joint's `flip` has the opposite
sense; format 5, a feature of a design with components lists its
`participants`; format 6, the XZ origin plane has the normal +Y, and an older
reference keeps the frame with the x axis along +X and the y axis along +Z;
format 28, a two-sided extrude follows its `direction`; format 40, the seeds
of a pattern or mirror and a construction plane reference are feature ids;
format 51, the second distance of a two-sided extrude stays on its own side
unless `second_follows_first` is set; and format 52, an `extrude` with
`through_all` true and no `to` target sets `through_all_by_direction` to true.

A two-sided extrude has the sides `first` (against the normal for a negative
`direction`) and `second` of `distance2`. A distance keeps its side whatever
its sign, so an extrude whose sides do not lie on the two sides of the sketch
plane has no neutral two-sided form.

### 3.11 Exactness

A value the document states is byte-exact and carries no note. Three kinds
of value are not stated, and each is noted in the source fidelity:

- A parameter's `value` evaluated from an expression that names other
  parameters is `derived`.
- A pcurve projected onto a cylindrical or conical face that carries
  a NURBS form is `derived`.
- The `definition` of a dimension parameter is this decoder's literal, built
  from the dimension's value, so it is `inferred`.
- The `schema` of a look is this decoder's own construction, so it is
  `inferred`.

A default that the migration of an earlier format supplies is an inference
of the migration, not a value of the document, and is noted in the source
fidelity:

- A pre-format-6 XZ origin plane frame rewritten to `+X`, `+Z` is `derived`
  on the sketch's `plane`.
- Pre-format-3 body look records whose `name` (`"Custom"`) and `opacity`
  (`1.0`) were synthesized mark `name` and `base_color` as `inferred` on the
  resulting appearance when no unmigrated look shares that appearance.
- Pre-format-5 features given synthesized `participants: ["*"]` and
  pre-format-52 extrudes given synthesized `through_all_by_direction: true`
  mark `definition` as `inferred` on the feature.

Unapplied stored-name upgrade steps and migration loss codes are tracked in
[`solidcraft-open-items.md`](solidcraft-open-items.md) (SC-08).

### 3.12 Plastic features

`boss`, `lip`, `rest`, and `snap_fit` have no neutral operation in this
format. Each decodes as a native operation of its kind, with its scalar
fields (`position`, `direction`, `height`, `width`, `thickness`, and so on)
and its parameter names. Each is charged `solidcraft/history.features-undecoded`.
A field of any native operation that has no native option form, such as a list
longer than an option holds, stays in the retained document, and one
`solidcraft/history.native-value-omitted` loss of the feature names it.
Their geometry is in the model cache, so the body they make decodes; only the
operation is native. A neutral form needs an operation in the IR, which is a
change to the shared feature schema and is not made by this codec.

### 3.13 Body transfers

A `body_transfer` records that the named `bodies` change owner from the
component `from` to the component `to`, with a `transform` that converts
their geometry into the destination frame. The cache holds each body in its
final component. When `transform` is the exact 4×4 identity matrix, the
native operation states `geometry: none`.

### 3.14 Pending changes

A design that lists `format_pending` is written by a build whose next format
has changes no release has shipped. The codec admits a format 58 design with pending changes when every listed
change is one of the eleven it knows by name:

`bounding-solid-side-margins`, `joint-lateral-offsets`,
`move-rotate-about-edge`, `render-coat-flakes`, `sketch-3d-constraints`,
`sketch-3d-dimensions`, `sketch-3d-relations`, `sketch-reference-placements`,
`step-import-solid-items`, `surface-sweep-exact-spline-path`, and
`whole-profile-holes-share-a-curve`.

The codec admits a format 111 design with pending changes when every listed
change is one of the four it knows by name: `extend-law-reference-face`,
`linked-component-folders`, `step-material`, and `unstitch-pieces-by-face`.

A listed change the decoder reads is applied: `joint-lateral-offsets` gives
the joints their `offset_xy`. A change it does not read is named by a loss.
A design listing any other change, or a format past 110, is
`solidcraft:unknown`: the decoder reads it with the grammar of its format, or
of format 110, and charges `solidcraft/source.dialect-unverified`.

### 3.15 Links, motion, and contact

A coordinate of a joint is named by the joint's id and an `index` into its
`values`. CADIR decision: a neutral joint coordinate starts where the two
frames meet, so it is the stored value plus the joint's `angle` for a turn and
plus its `offset` for a slide. The decoder states every value below so, and
the writer takes the amount off again.

A `link` drives coordinate `ib` of joint `b` by coordinate `ia` of joint `a`:
`b = ratio * a + offset`. A `coupling` states the mechanism behind the link: a
`gear` with the radii `ra` and `rb`, a `rack_pinion` with a `radius`, a `screw` with a `pitch`, or a `cam` with a `profile`, a `follower`,
and the `lift` at equal steps of one turn. Each link is a `Joint` feature of
the joints' group with a `Coupling` that picks the two joints. A link without
a `coupling` is `Linear`. A `rack_pinion` is stated from the pinion to the
rack, whichever is `a`. Where a screw couples the two coordinates of one
`cylindrical` joint, the feature has that joint's connectors and picks none.

A study has `steps`, `keys`, `configs`, and `params`. An entry of `keys` names
a coordinate and lists `points` of a step and a value, with `easings` (`linear`,
`ease_in`, `ease_out`, `ease_in_out`, `step`) or `curves` (formulas in `t`)
between them, and `exprs` that give the values. A trace names the 3D curve
`wire` of `sketch` that holds the path of a `point` of the part at
`occurrence`, under a `motion` along one `joint` coordinate or a `study`. The
curve is a member of the sketch's `wires`, and its `fit` points are the
`positions` of the trace.

`contact_sets` lists occurrences that stop each other, and
`contact_all` is a set of every part. A set applies where `contact_enabled` is
true and the set is not `suppressed`. `intended_contacts` lists pairs of
occurrences or bodies that touch by design, each with a `reason`.

A record that does not read stays in the retained document, and
`solidcraft/assembly.motion-undecoded` names it. A study does not read where one
of its keys names a joint, a configuration, or a parameter that does not read. A
cam link without a `lift` has a lift that is not computed. The other members of the
section (`origins`, `exploded`, `rigid_groups`, `item_numbers`, `poses`,
`mirrors`) have no neutral form here, and
`solidcraft/assembly.links-undecoded` names them.

### 3.16 Welds

`welds` lists the welds, each with an `id`, a `number`, an optional `label`
that is shown in its place, `settings`, and a `suppressed` flag.
`weld_sequence` lists weld ids in the order of welding, and `weld_bodies`
pairs a weld with a feature that holds a copy of its bead.

`weld_type` is `fillet`, `butt`, `edge`, `plug`, `spot`, `seam`, `stud`,
`surfacing`, or `tack`. A `butt` weld has a `groove`, a `penetration`, and a
`root`. `picks` groups what the weld runs along by role (`line`, `groove`,
`point`, `hole`, `ring`, `area`, `backing`, `start`). A pick is a `point`, or a
point on an `edge` or a `face` of `body` with its persistent `name`. A `path` of
sketch curves takes the place of the picks. `size` has these keys, in
millimetres:

| Key | Size |
| --- | --- |
| `a` | Throat. |
| `z`, or `z1` and `z2` | Leg, or the two legs. |
| `s` | Depth of penetration. |
| `h`, `h2` | Height of the reinforcement, and of the second half. |
| `d`, `w`, `t` | Diameter, width, thickness. |
| `l`, `e`, `n` | Length, pitch, and count of the elements. |
| `o` | Inset of a row of spots. |

`side` is the side of the symbol's arrow that the settings state. `both_sides`
puts the weld on the other side too, as `other_side` states it or equal.
`spans` and `staggered` state an intermittent weld, `extent` a start and a
length, `ends` and `last_end` the ends, `corners` the turn at a corner, and
`passes` the passes of each layer. `process`, `position`, `quality`, `wps`,
`filler`, `treatment`, `density` (kg/m³), and `ndt` (percent by method) state
the procedure.

CADIR decision: an absent `penetration` is full, an absent `root` as welded,
an absent `face` convex, and an absent `ends` square, as the format's defaults
state. The path is an operand of the role `solidcraft:path`. A setting without
a neutral field is a native option, and one that only selects how the weld is
drawn is a source setting. A weld that does not read stays in the retained
section, and `solidcraft/history.weld-undecoded` names it.

A document refuses a weld whose settings do not fit its type. An `angle`, a
`root_face`, and a `root_radius` belong to a weld with a `path`, and partial
penetration needs an `s`. The writer leaves out a setting that a document
refuses, or the weld where its type or sizes do not fit, and reports it with
`solidcraft/writer.weld-omitted`.

### 3.17 Cable routes

A route has an `id`, a `name`, an `od` or a `section` of kind `ribbon` with a
`width` and a `thickness`, `anchors`, and the `lengths` of its spans. An anchor
has the `point` in the frame of the part at the path `occurrence`, a bend
`radius`, the flags `round` and `slides`, a `direction`, and the `normal` of a
ribbon's face. `component` repeats the component of the last occurrence.
`lengths` that do not have one length for each span stay a native option of the
route. `accepted` holds the `spans`, `anchors`, and `directions` of the shape that the
user accepted. A route that does not read stays in the retained section, and
`solidcraft/history.cable-route-undecoded` names it.

### 3.18 Configuration rules

`configs` holds a table (`columns`, `rows`) and `rules`. A rule has a `name`,
`enabled`, `enforce_on_edit`, a `condition`, and an `effect`. A condition is
`always`, `all`, `any`, `not`, a `parameter` comparison (`eq`, `ne`, `lt`,
`le`, `gt`, `ge`), or a `suppression` test. An effect is `drive_parameter`,
`drive_suppression`, `parameter_range`, or `allow_parameter_values`. The rules
decode as the `ConfigurationRules` of the root's scope. The table and the
other members stay in the retained section, and
`solidcraft/history.configuration-undecoded` names them.

### 3.19 Writing these records

The writer numbers welds, routes, studies, and contact sets from 1 in the
order of the document, and joints and links after the features. A record that
a design document cannot hold is left out whole or in part, and one loss of
its kind names each part: `solidcraft/writer.weld-omitted`,
`solidcraft/writer.cable-route-omitted`,
`solidcraft/writer.configuration-rule-omitted`,
`solidcraft/writer.motion-omitted`, `solidcraft/writer.view-omitted`, or
`solidcraft/writer.material-data-omitted`. A design document has these records
in its root component only. It has no table of configurations that a study's
key could name in what this writer states, no duration of a step, and no
one-ended range.

A feature of a type that has no neutral operation is a native operation, and
its native options are the fields of its record. The writer states the record
of a `chamfer`, `draft`, `fillet`, `hole`, `offset_face`, `shell`, `thread`
or `rib` again from those fields when each feature keeps its id and each
parameter keeps its name. A web is a `rib` record whose `web` is true. A rib
or a web that stays a body of its own states `new_body` and the name of the
body in `body_names`, so the bodies of the later features keep their names.

The name of an edge of a primitive, such as `F3:+x|F3:+y`, has no neutral
form. The decoder keeps the `edges` and `edge_names` of a fillet or a chamfer
whose names have none as the text of the source fields, and it keeps the
`body` of the record as a source setting. The writer states the three fields
again when each feature keeps its id.
