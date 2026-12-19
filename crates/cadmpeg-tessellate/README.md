# cadmpeg-tessellate

`cadmpeg-tessellate` provides display tessellation for B-rep faces in a [`cadmpeg-ir`][ir] model.

`Tessellator` triangulates each face in its surface parameter plane, and `Tessellator::faces` meshes several faces on worker threads. Face loops build from coedge pcurves when they lie on their edges, falling back to inverted 3D edge samples. Adjacent faces share edge samples so face meshes meet cleanly along shared edges. The trimmed domain refines until chordal deviation and normal-angle bounds hold.

Each `FaceMesh` also returns directed parameter-space coedge traces (`CoedgeTrace`) and the maximum boundary-to-surface deviation. When `pcurve_tolerance` is set, any trace whose chords exceed that tolerance also includes a cubic B-spline pcurve (`DerivedPcurve`) built from Hermite spans verified against the edge curve at their midpoints and quarter-points.

## Install

```sh
cargo add cadmpeg-tessellate cadmpeg-ir
```

## Tessellate a face

```rust
use cadmpeg_tessellate::{Options, Tessellator};

let cube = cadmpeg_ir::examples::unit_cube().expect("fixture");
let mut tessellator = Tessellator::new(&cube, Options::default());
let face = &cube.geometry.faces[0].id;
let mesh = tessellator.face(face).expect("planar face");
assert_eq!(mesh.triangles.len(), 2);
```

`Options` controls:

- `chord`: maximum chordal distance (model units, default `0.01`).
- `angle`: maximum normal angle between adjacent vertices or boundary segments (radians, default `0.25`).
- `pcurve_tolerance`: optional tighter tolerance for derived pcurves.
- `max_vertices`: vertex cap per face mesh (default `200_000`).

## Documentation

- [API documentation][docs]
- [Architecture][architecture]
- [Clean-room and legal policy][legal]
- [Repository][repo]

Requires Rust 1.89 or later. Licensed under Apache-2.0.

[architecture]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/architecture.md
[docs]: https://docs.rs/cadmpeg-tessellate
[ir]: https://docs.rs/cadmpeg-ir
[legal]: https://github.com/cadmpeg/cadmpeg/blob/main/LEGAL.md
[repo]: https://github.com/cadmpeg/cadmpeg
