// SPDX-License-Identifier: Apache-2.0
//! Trim curves read from placed pcurves of a face that does not mesh.

use std::f64::consts::FRAC_PI_2;

use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeInput, Encoder};
use cadmpeg_ir::geometry::analytic::{CircleCurve, CylinderSurface, LineCurve};
use cadmpeg_ir::geometry::pcurve::{
    LinePcurve, Pcurve, PcurveGeometry, PcurveMetadata, PlacedPcurve,
};
use cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange;
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, PlacedSurface, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface,
    SurfaceGeometry,
};
use cadmpeg_ir::ids::{
    BodyId, CoedgeId, CurveId, EdgeId, FaceId, LoopId, PcurveId, PointId, RegionId, ShellId,
    SurfaceId, VertexId,
};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::topology::{
    Body, BodyKind, Coedge, Edge, EdgeCarrier, EdgeEnds, Face, FaceLoops, Loop, LoopBoundary,
    LoopRing, PcurveUse, Point, Region, Sense, Shell, Vertex,
};
use cadmpeg_ir::transform::{Transform, Transform2};
use cadmpeg_ir::CadIr;

use crate::UsdCodec;

fn id<T>(mint: fn(String) -> Result<T, cadmpeg_ir::ids::IdentityError>, key: &str) -> T {
    mint(format!("test:model:placed-trim#{key}")).unwrap()
}

/// A sheet on the unit cylinder about `z` under a uniform scale of 2, over
/// the basis parameters `u ∈ [0, π/2]` and `v ∈ [0, 1]`. Each coedge has a
/// placed line pcurve under the identity map that lies `0.25` above its side
/// in `v`. The pcurves lie off their edges, and the placement is no proper
/// rigid move, so the face does not mesh, and its trim curves can come only
/// from the placed pcurves, each the edge curve's image on the angle branch
/// of its pcurve.
fn scaled_patch() -> CadIr {
    let offset = 0.25;
    let mut ir = CadIr::empty();
    ir.geometry.surfaces.push(Surface {
        id: id(SurfaceId::mint, "surface"),
        source_object: None,
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Transformed(
            PlacedSurface::try_new(
                Box::new(SolvedSurfaceGeometry::Cylinder(
                    CylinderSurface::try_new(
                        Point3::new(0.0, 0.0, 0.0),
                        Vector3::new(0.0, 0.0, 1.0),
                        Vector3::new(1.0, 0.0, 0.0),
                        1.0,
                    )
                    .unwrap(),
                )),
                Transform::affine([
                    [2.0, 0.0, 0.0, 0.0],
                    [0.0, 2.0, 0.0, 0.0],
                    [0.0, 0.0, 2.0, 0.0],
                ])
                .unwrap(),
            )
            .unwrap(),
        )),
    });
    let corners = [
        ("a", Point3::new(2.0, 0.0, 0.0)),
        ("b", Point3::new(0.0, 2.0, 0.0)),
        ("c", Point3::new(0.0, 2.0, 2.0)),
        ("d", Point3::new(2.0, 0.0, 2.0)),
    ];
    for (key, position) in corners {
        ir.geometry.points.push(Point::new(
            id(PointId::mint, key),
            cadmpeg_ir::units::FinitePoint3::new(position).unwrap(),
            None,
        ));
        ir.geometry.vertices.push(Vertex {
            id: id(VertexId::mint, key),
            point: id(PointId::mint, key),
            tolerance: None,
        });
    }
    let circle = |height: f64| {
        SolvedCurveGeometry::Circle(
            CircleCurve::try_new(
                Point3::new(0.0, 0.0, height),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                2.0,
            )
            .unwrap(),
        )
    };
    let rising = |x: f64, y: f64| {
        SolvedCurveGeometry::Line(
            LineCurve::try_new(Point3::new(x, y, 0.0), Vector3::new(0.0, 0.0, 1.0)).unwrap(),
        )
    };
    // (side, curve, edge range, ends, coedge sense, pcurve origin, pcurve direction)
    let sides = [
        (
            "bottom",
            circle(0.0),
            [0.0, FRAC_PI_2],
            ["a", "b"],
            Sense::Forward,
            [0.0, offset],
            [1.0, 0.0],
        ),
        (
            "right",
            rising(0.0, 2.0),
            [0.0, 2.0],
            ["b", "c"],
            Sense::Forward,
            [FRAC_PI_2, offset],
            [0.0, 0.5],
        ),
        (
            "top",
            circle(2.0),
            [0.0, FRAC_PI_2],
            ["d", "c"],
            Sense::Reversed,
            [0.0, 1.0 + offset],
            [1.0, 0.0],
        ),
        (
            "left",
            rising(2.0, 0.0),
            [0.0, 2.0],
            ["a", "d"],
            Sense::Reversed,
            [0.0, offset],
            [0.0, 0.5],
        ),
    ];
    for (side, curve, range, [start, end], sense, origin, direction) in sides {
        ir.geometry.curves.push(Curve {
            id: id(CurveId::mint, side),
            source_object: None,
            parameter_range: None,
            geometry: CurveGeometry::Solved(curve),
        });
        ir.geometry.edges.push(Edge {
            id: id(EdgeId::mint, side),
            carrier: EdgeCarrier::new(Some(id(CurveId::mint, side)), Some(range)).unwrap(),
            ends: Some(EdgeEnds::new(
                id(VertexId::mint, start),
                id(VertexId::mint, end),
            )),
            tolerance: None,
        });
        ir.geometry.pcurves.push(Pcurve {
            id: id(PcurveId::mint, side),
            geometry: PcurveGeometry::Transformed(
                PlacedPcurve::try_new(
                    Box::new(PcurveGeometry::Line(
                        LinePcurve::try_new(
                            Point2::new(origin[0], origin[1]),
                            Point2::new(direction[0], direction[1]),
                        )
                        .unwrap(),
                    )),
                    Transform2::affine([[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]).unwrap(),
                )
                .unwrap(),
            ),
            metadata: PcurveMetadata::general(None, None, None),
        });
        ir.geometry.coedges.push(Coedge {
            id: id(CoedgeId::mint, side),
            owner_loop: id(LoopId::mint, "loop"),
            edge: id(EdgeId::mint, side),
            radial_next: id(CoedgeId::mint, side),
            sense,
            pcurves: vec![PcurveUse {
                pcurve: id(PcurveId::mint, side),
                isoparametric: None,
                parameter_range: Some(DirectedParameterRange::new(range).unwrap()),
            }],
            use_curve: None,
        });
    }
    ir.geometry.loops.push(Loop {
        id: id(LoopId::mint, "loop"),
        face: id(FaceId::mint, "face"),
        boundary: LoopBoundary::Ring(
            LoopRing::new(
                ["bottom", "right", "top", "left"]
                    .into_iter()
                    .map(|side| id(CoedgeId::mint, side))
                    .collect(),
                Vec::new(),
            )
            .unwrap(),
        ),
    });
    ir.geometry.faces.push(Face {
        non_boundary_wires: Vec::new(),
        id: id(FaceId::mint, "face"),
        shell: id(ShellId::mint, "shell"),
        surface: id(SurfaceId::mint, "surface"),
        sense: Sense::Forward,
        loops: FaceLoops::classified(id(LoopId::mint, "loop"), Vec::new()),
        name: None,
        color: None,
        tolerance: None,
    });
    ir.geometry.shells.push(Shell::new(
        id(ShellId::mint, "shell"),
        id(RegionId::mint, "region"),
    ));
    ir.geometry.regions.push(Region::new(
        id(RegionId::mint, "region"),
        id(BodyId::mint, "sheet"),
        vec![id(ShellId::mint, "shell")],
    ));
    ir.geometry.bodies.push(Body {
        id: id(BodyId::mint, "sheet"),
        kind: BodyKind::Sheet,
        transform: None,
        name: Some("Patch".to_owned()),
        color: None,
        visible: None,
        unstated: None,
    });
    ir.finalize();
    ir
}

/// The export loss codes and messages of the USD write of `ir`.
fn losses(ir: &CadIr) -> Vec<(String, String)> {
    UsdCodec
        .plan(EncodeInput::new(ir, None).with_target(TargetRequest::Explicit("usda-1.0")))
        .unwrap()
        .report()
        .losses
        .iter()
        .map(|loss| (loss.code.to_string(), loss.message.clone()))
        .collect()
}

fn has(losses: &[(String, String)], code: &str) -> bool {
    losses.iter().any(|(found, _)| found.ends_with(code))
}

/// The face does not mesh, so the body has no trim curves unless the codec
/// reads its placed pcurves. Their trim curves join end to start, and the
/// codec writes them as the body's trim curves (spec usd.md §17.2, placed
/// pcurves).
#[test]
fn placed_trims_that_join_are_written() {
    let losses = losses(&scaled_patch());
    assert!(has(&losses, "export.face-not-written"), "{losses:?}");
    assert!(!has(&losses, "export.brep-untrimmed"), "{losses:?}");
    assert!(!has(&losses, "export.brep-not-written"), "{losses:?}");
}
