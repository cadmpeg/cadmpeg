// SPDX-License-Identifier: Apache-2.0
//! A sheet face whose curve-bounded surface leaves its outer boundary
//! implicit and states one square hole.

use cadmpeg_ir::geometry::analytic::{LineCurve, PlaneSurface};
use cadmpeg_ir::geometry::nurbs::{NurbsPoleGrid, NurbsSurface, NurbsSurfaceAxis};
use cadmpeg_ir::geometry::pcurve::{LinePcurve, Pcurve, PcurveGeometry, PcurveMetadata};
use cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::{
    ProceduralSurface, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{
    BodyId, CoedgeId, CurveId, EdgeId, FaceId, LoopId, PcurveId, ProceduralSurfaceId, RegionId,
    ShellId, SurfaceId,
};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::topology::{
    Body, BodyKind, Coedge, Face, FaceLoops, Loop, LoopBoundary, LoopRing, PcurveUse, Region,
    Sense, Shell,
};
use cadmpeg_ir::CadIr;
use cadmpeg_test_support::model::{id, push_edge, push_vertex};

/// Side length of the hole square.
pub(crate) const HOLE_SIDE: f64 = 0.5;

/// Corners of the hole, clockwise in `(u, v)` and in model `(x, y)`.
const HOLE: [[f64; 2]; 4] = [[0.25, 0.25], [0.25, 0.75], [0.75, 0.75], [0.75, 0.25]];

/// The plane `z = 0` with `(u, v) = (x, y)`.
pub(crate) fn unbounded_plane() -> SolvedSurfaceGeometry {
    SolvedSurfaceGeometry::Plane(
        PlaneSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .expect("plane"),
    )
}

/// The bilinear patch on the unit square of `z = 0` with
/// `(u, v) = (x, y)` on `[0, 1] x [0, 1]`.
pub(crate) fn unit_square_patch() -> SolvedSurfaceGeometry {
    unit_square_patch_declaring(false)
}

/// [`unit_square_patch`] with its declared normal along the cross product of its
/// partials, or against it where `normal_reversed`.
pub(crate) fn unit_square_patch_declaring(normal_reversed: bool) -> SolvedSurfaceGeometry {
    let rows = vec![
        vec![Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 1.0, 0.0)],
        vec![Point3::new(1.0, 0.0, 0.0), Point3::new(1.0, 1.0, 0.0)],
    ];
    let axis = || NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false);
    SolvedSurfaceGeometry::Nurbs(
        NurbsSurface::new(
            axis(),
            axis(),
            NurbsPoleGrid::from_lanes(rows, None).expect("pole grid"),
            normal_reversed,
        )
        .expect("bilinear patch"),
    )
}

/// The patch of degree one in both parameters whose pole rows along `u` are
/// `rows`, each at its height.
fn polyhedral_patch(rows: &[([[f64; 2]; 4], f64)]) -> SolvedSurfaceGeometry {
    let count = rows.len();
    let poles = (0..4)
        .map(|along| {
            rows.iter()
                .map(|(points, height)| {
                    let [x, y] = points[along];
                    Point3::new(x, y, *height)
                })
                .collect()
        })
        .collect();
    let axis = |count: usize| {
        let inner = (0..count).map(index_value);
        let last = index_value(count - 1);
        let knots = std::iter::once(0.0)
            .chain(inner)
            .chain([last])
            .collect::<Vec<_>>();
        NurbsSurfaceAxis::new(1, knots, false)
    };
    SolvedSurfaceGeometry::Nurbs(
        NurbsSurface::new(
            axis(4),
            axis(count),
            NurbsPoleGrid::from_lanes(poles, None).expect("pole grid"),
            false,
        )
        .expect("polyhedral patch"),
    )
}

fn index_value(index: usize) -> f64 {
    cadmpeg_core::convert::f64_from_index(index).expect("small index")
}

/// The patch between the rows `low` and `high`, one unit apart.
pub(crate) fn ruled_patch(low: [[f64; 2]; 4], high: [[f64; 2]; 4]) -> SolvedSurfaceGeometry {
    polyhedral_patch(&[(low, 0.0), (high, 1.0)])
}

/// The patch from the point `tip` over the row `middle` to a point above
/// `tip`.
pub(crate) fn spindle_patch(middle: [[f64; 2]; 4], tip: [f64; 2]) -> SolvedSurfaceGeometry {
    polyhedral_patch(&[([tip; 4], 0.0), (middle, 1.0), ([tip; 4], 2.0)])
}

/// The patch from the point `tip` over the row `middle` back to `tip`.
pub(crate) fn pinched_ring_patch(middle: [[f64; 2]; 4], tip: [f64; 2]) -> SolvedSurfaceGeometry {
    polyhedral_patch(&[([tip; 4], 0.0), (middle, 1.0), ([tip; 4], 0.0)])
}

/// A sheet with one face of `sense` on a curve-bounded surface over
/// `support` whose outer boundary is implicit. Its one loop is the hole
/// square of [`HOLE_SIDE`], wound so the face lies outside it.
pub(crate) fn implicit_outer_sheet(support: SolvedSurfaceGeometry, sense: Sense) -> CadIr {
    let mut ir = CadIr::empty();
    for (index, [x, y]) in HOLE.into_iter().enumerate() {
        let key = format!("hole-{index}");
        push_vertex(&mut ir, &key, Point3::new(x, y, 0.0));
    }
    let mut coedges = Vec::new();
    for (index, [x, y]) in HOLE.into_iter().enumerate() {
        let key = format!("hole-{index}");
        let next = HOLE[(index + 1) % HOLE.len()];
        let direction = [(next[0] - x) / HOLE_SIDE, (next[1] - y) / HOLE_SIDE];
        push_edge(
            &mut ir,
            &key,
            SolvedCurveGeometry::Line(
                LineCurve::try_new(
                    Point3::new(x, y, 0.0),
                    Vector3::new(direction[0], direction[1], 0.0),
                )
                .expect("line"),
            ),
            [0.0, HOLE_SIDE],
            [&key, &format!("hole-{}", (index + 1) % HOLE.len())],
        );
        ir.geometry.pcurves.push(Pcurve {
            id: id(PcurveId::mint, "pcurve", &key),
            geometry: PcurveGeometry::Line(
                LinePcurve::try_new(Point2::new(x, y), Point2::new(direction[0], direction[1]))
                    .expect("line pcurve"),
            ),
            metadata: PcurveMetadata::default(),
        });
        let (coedge_sense, range) = match sense {
            Sense::Forward => (Sense::Forward, [0.0, HOLE_SIDE]),
            Sense::Reversed => (Sense::Reversed, [HOLE_SIDE, 0.0]),
        };
        coedges.push(Coedge {
            id: id(CoedgeId::mint, "coedge", &key),
            owner_loop: id(LoopId::mint, "loop", "hole"),
            edge: id(EdgeId::mint, "edge", &key),
            radial_next: id(CoedgeId::mint, "coedge", &key),
            sense: coedge_sense,
            pcurves: vec![PcurveUse {
                pcurve: id(PcurveId::mint, "pcurve", &key),
                isoparametric: None,
                parameter_range: Some(DirectedParameterRange::new(range).expect("range")),
            }],
            use_curve: None,
        });
    }
    if sense == Sense::Reversed {
        coedges.reverse();
    }
    let ring = coedges.iter().map(|coedge| coedge.id.clone()).collect();
    ir.geometry.coedges.extend(coedges);
    ir.geometry.surfaces.push(Surface {
        id: id(SurfaceId::mint, "surface", "support"),
        geometry: SurfaceGeometry::Solved(support.clone()),
        source_object: None,
    });
    ir.geometry.surfaces.push(Surface {
        id: id(SurfaceId::mint, "surface", "face"),
        geometry: SurfaceGeometry::Procedural {
            construction: id(ProceduralSurfaceId::mint, "procedural-surface", "face"),
            cache: Some(support),
        },
        source_object: None,
    });
    ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
        id(ProceduralSurfaceId::mint, "procedural-surface", "face"),
        ProceduralSurfaceDefinition::CurveBounded {
            support: id(SurfaceId::mint, "surface", "support"),
            boundaries: (0..HOLE.len())
                .map(|index| id(CurveId::mint, "curve", &format!("hole-{index}")))
                .collect(),
            boundary_pcurves: (0..HOLE.len())
                .map(|index| id(PcurveId::mint, "pcurve", &format!("hole-{index}")))
                .collect(),
            implicit_outer: true,
        },
        None,
    ));
    ir.geometry.loops.push(Loop {
        id: id(LoopId::mint, "loop", "hole"),
        face: id(FaceId::mint, "face", "sheet"),
        boundary: LoopBoundary::Ring(LoopRing::new(ring, Vec::new()).expect("non-empty ring")),
    });
    ir.geometry.faces.push(Face {
        id: id(FaceId::mint, "face", "sheet"),
        shell: id(ShellId::mint, "shell", "sheet"),
        surface: id(SurfaceId::mint, "surface", "face"),
        sense,
        loops: FaceLoops::unspecified(vec![id(LoopId::mint, "loop", "hole")]),
        name: None,
        color: None,
        tolerance: None,
    });
    ir.geometry.shells.push(Shell::new(
        id(ShellId::mint, "shell", "sheet"),
        id(RegionId::mint, "region", "sheet"),
    ));
    ir.geometry.regions.push(Region::new(
        id(RegionId::mint, "region", "sheet"),
        id(BodyId::mint, "body", "sheet"),
        vec![id(ShellId::mint, "shell", "sheet")],
    ));
    ir.geometry.bodies.push(Body {
        id: id(BodyId::mint, "body", "sheet"),
        kind: BodyKind::Sheet,
        transform: None,
        name: None,
        color: None,
        visible: None,
        unstated: None,
    });
    ir.finalize();
    ir
}
