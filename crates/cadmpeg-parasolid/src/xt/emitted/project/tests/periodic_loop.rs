// SPDX-License-Identifier: Apache-2.0
//! Unit tests of the alignment of loop pcurves on a periodic surface.

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::geometry::analytic::TorusSurface;
use cadmpeg_ir::geometry::pcurve::{
    LinePcurve, Pcurve, PcurveGeometry, PcurveMetadata, PcurveNurbs, PcurveNurbsPoles,
};
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, Surface, SurfaceGeometry};
use cadmpeg_ir::ids::{CoedgeId, CurveId, EdgeId, FaceId, LoopId, PcurveId, ShellId, SurfaceId};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::topology::{Coedge, Edge, EdgeCarrier, Face, FaceLoops, Loop, LoopBoundary};
use cadmpeg_ir::topology::{LoopRing, PcurveUse, Sense};

use crate::xt::emitted::project::site::align_periodic_loop_pcurves;
use crate::xt::emitted::project::ProjectedBrep;

const EPS_PARAMETER: f64 = 1.0e-12;

fn key(kind: &str, name: &str) -> String {
    format!("test:{kind}:entity#{name}")
}

/// A torus face whose loop holds an edge without a pcurve, an edge whose
/// pcurve runs from `(2.6, -3.0)` to `(2.4, -pi)`, and an edge on the line
/// `v = pi` from `u = 2.4` to `u = 2.6`: the second pcurve ends one turn of
/// `v` below the start of the third.
fn torus_loop() -> ProjectedBrep {
    let surface = SurfaceId::mint(key("surface", "torus")).unwrap();
    let face = FaceId::mint(key("face", "torus")).unwrap();
    let lp = LoopId::mint(key("loop", "torus")).unwrap();
    let coedges: Vec<_> = (0..3)
        .map(|index| CoedgeId::mint(key("coedge", &index.to_string())).unwrap())
        .collect();
    let edges: Vec<_> = (0..3)
        .map(|index| EdgeId::mint(key("edge", &index.to_string())).unwrap())
        .collect();
    let pcurves = [
        PcurveId::mint(key("pcurve", "1")).unwrap(),
        PcurveId::mint(key("pcurve", "2")).unwrap(),
    ];
    let mut brep = ProjectedBrep::default();
    brep.surfaces.push(Surface {
        id: surface.clone(),
        source_object: None,
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(
            TorusSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                6.0,
                1.0,
            )
            .unwrap(),
        )),
    });
    brep.faces.push(Face {
        non_boundary_wires: Vec::new(),
        id: face.clone(),
        shell: ShellId::mint(key("shell", "torus")).unwrap(),
        surface,
        sense: Sense::Forward,
        loops: FaceLoops::unspecified(vec![lp.clone()]),
        name: None,
        color: None,
        tolerance: None,
    });
    brep.loops.push(Loop {
        id: lp.clone(),
        face,
        boundary: LoopBoundary::Ring(LoopRing::new(coedges.clone(), Vec::new()).unwrap()),
    });
    let ranges = [None, None, Some([2.4, 2.6])];
    for index in 0..3 {
        brep.edges.push(Edge {
            id: edges[index].clone(),
            carrier: EdgeCarrier::new(
                Some(CurveId::mint(key("curve", &index.to_string())).unwrap()),
                ranges[index],
            )
            .unwrap(),
            ends: None,
            tolerance: None,
        });
        brep.coedges.push(Coedge {
            id: coedges[index].clone(),
            owner_loop: lp.clone(),
            edge: edges[index].clone(),
            radial_next: coedges[index].clone(),
            sense: Sense::Forward,
            pcurves: (index > 0)
                .then(|| PcurveUse {
                    pcurve: pcurves[index - 1].clone(),
                    isoparametric: None,
                    parameter_range: None,
                })
                .into_iter()
                .collect(),
            use_curve: None,
        });
    }
    let nurbs = PcurveNurbs::new(
        1,
        vec![0.0, 0.0, 1.0, 1.0],
        PcurveNurbsPoles::Polynomial {
            points: vec![
                Point2::new(2.6, -3.0),
                Point2::new(2.4, -std::f64::consts::PI),
            ],
        },
        false,
    )
    .unwrap();
    brep.pcurves.push(Pcurve {
        id: pcurves[0].clone(),
        geometry: PcurveGeometry::Nurbs { nurbs },
        metadata: PcurveMetadata::general(None, None, None),
    });
    brep.pcurves.push(Pcurve {
        id: pcurves[1].clone(),
        geometry: PcurveGeometry::Line(
            LinePcurve::try_new(
                Point2::new(0.0, std::f64::consts::PI),
                Point2::new(1.0, 0.0),
            )
            .unwrap(),
        ),
        metadata: PcurveMetadata::general(None, None, None),
    });
    brep
}

#[test]
fn a_loop_pcurve_one_turn_off_its_neighbour_moves_by_that_turn() {
    let mut brep = torus_loop();
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    align_periodic_loop_pcurves(&ctx, &mut brep, &std::collections::BTreeMap::new(), None).unwrap();
    let PcurveGeometry::Nurbs { nurbs } = &brep.pcurves[0].geometry else {
        panic!("a B-spline pcurve");
    };
    let PcurveNurbsPoles::Polynomial { points } = nurbs.pole_rows() else {
        panic!("a polynomial pcurve");
    };
    let expected = [
        [2.6, std::f64::consts::TAU - 3.0],
        [2.4, std::f64::consts::PI],
    ];
    for (pole, expected) in points.iter().zip(expected) {
        let pole = pole.get();
        assert!((pole.u - expected[0]).abs() <= EPS_PARAMETER, "{pole:?}");
        assert!((pole.v - expected[1]).abs() <= EPS_PARAMETER, "{pole:?}");
    }
    let PcurveGeometry::Line(line) = &brep.pcurves[1].geometry else {
        panic!("a line pcurve");
    };
    assert_eq!(line.origin().get(), Point2::new(0.0, std::f64::consts::PI));
}
