// SPDX-License-Identifier: Apache-2.0

use super::{add_face, add_square_face, model_with_body, set_shell_faces};
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_test_support::ids::mint;

#[test]
fn circular_arc_trim_disambiguates_coincident_planar_supports() {
    let mut ir = model_with_body();
    let target = add_square_face(&mut ir, "arc-target", 0.0);
    let competitor = add_face(
        &mut ir,
        "arc-competitor",
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
        )),
        [
            Point3::new(2.0, 0.0, 0.0),
            Point3::new(0.0, 2.0, 0.0),
            Point3::new(0.0, 1.0, 0.0),
            Point3::new(1.0, 0.0, 0.0),
        ],
    );
    for (curve_id, radius) in [
        ("synthetic:test:curve#curve-arc-competitor-0", 2.0),
        ("synthetic:test:curve#curve-arc-competitor-2", 1.0),
    ] {
        ir.geometry
            .curves
            .iter_mut()
            .find(|curve| curve.id.as_str() == curve_id)
            .unwrap()
            .geometry = CurveGeometry::Solved(SolvedCurveGeometry::Circle(
            cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                radius,
            )
            .unwrap(),
        ));
    }
    set_shell_faces(&mut ir, &[target.clone(), competitor]);
    ir.model.tessellations.push(super::mesh_from(
        "synthetic:test:tessellation#arc-trim-mesh",
        vec![
            Point3::new(0.25, -0.75, 0.0),
            Point3::new(1.75, -0.75, 0.0),
            Point3::new(1.0, -0.25, 0.0),
        ],
        vec![[0, 1, 2]],
    ));

    assert_eq!(
        assign_unique_surface_owners!(&mut ir).unwrap(),
        vec!["synthetic:test:tessellation#arc-trim-mesh"]
    );
    assert_eq!(ir.model.tessellations[0].of.faces(), vec![target]);
    assert_eq!(
        ir.model.tessellations[0].of.body().cloned(),
        Some(mint::<BodyId>("synthetic:test:body#body"))
    );
}

#[test]
fn major_circular_arc_trim_uses_edge_parameter_range() {
    use cadmpeg_ir::topology::ParameterInterval;
    let mut ir = model_with_body();
    let plane = || {
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
        ))
    };
    let circle = || {
        CurveGeometry::Solved(SolvedCurveGeometry::Circle(
            cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                2.0,
            )
            .unwrap(),
        ))
    };
    let major = super::add_face(
        &mut ir,
        "major",
        plane(),
        [
            Point3::new(2.0, 0.0, 0.0),
            Point3::new(0.0, -2.0, 0.0),
            Point3::new(1.0, -1.0, 0.0),
            Point3::new(1.0, 1.0, 0.0),
        ],
    );
    // Replace face loop with 2 edges: 270° arc (0..3*PI/2) and closing chord.
    let major_loop_id = match ir
        .geometry
        .faces
        .iter()
        .find(|f| f.id == major)
        .unwrap()
        .loops
        .boundary()
        .unwrap()
    {
        cadmpeg_ir::topology::FaceBoundary::Unspecified([loop_id, ..])
        | cadmpeg_ir::topology::FaceBoundary::Classified { outer: loop_id, .. } => loop_id.clone(),
        cadmpeg_ir::topology::FaceBoundary::Unspecified(_) => panic!("expected loop"),
    };
    let major_coedges: Vec<_> = ir
        .geometry
        .loops
        .iter()
        .find(|l| l.id == major_loop_id)
        .unwrap()
        .coedges()
        .to_vec();
    let loop_mut = ir
        .geometry
        .loops
        .iter_mut()
        .find(|l| l.id == major_loop_id)
        .unwrap();
    loop_mut.boundary = cadmpeg_ir::topology::LoopBoundary::Ring(
        cadmpeg_ir::topology::LoopRing::new(major_coedges[..2].to_vec(), Vec::new()).unwrap(),
    );
    let arc_curve_id = "synthetic:test:curve#curve-major-0";
    ir.geometry
        .curves
        .iter_mut()
        .find(|c| c.id.as_str() == arc_curve_id)
        .unwrap()
        .geometry = circle();
    let arc_edge_id = ir
        .geometry
        .coedges
        .iter()
        .find(|c| c.id == major_coedges[0])
        .unwrap()
        .edge
        .clone();
    ir.geometry
        .edges
        .iter_mut()
        .find(|e| e.id == arc_edge_id)
        .unwrap()
        .set_param_range(Some(
            ParameterInterval::new([0.0, 1.5 * std::f64::consts::PI]).unwrap(),
        ));
    let chord_edge_id = ir
        .geometry
        .coedges
        .iter()
        .find(|c| c.id == major_coedges[1])
        .unwrap()
        .edge
        .clone();
    let end_v = ir
        .geometry
        .edges
        .iter()
        .find(|e| e.id == arc_edge_id)
        .unwrap()
        .end()
        .unwrap()
        .clone();
    let start_v = ir
        .geometry
        .edges
        .iter()
        .find(|e| e.id == arc_edge_id)
        .unwrap()
        .start()
        .unwrap()
        .clone();
    ir.geometry
        .edges
        .iter_mut()
        .find(|e| e.id == chord_edge_id)
        .unwrap()
        .ends = Some(cadmpeg_ir::topology::EdgeEnds::new(end_v, start_v));

    let minor = super::add_face(
        &mut ir,
        "minor",
        plane(),
        [
            Point3::new(0.0, -2.0, 0.0),
            Point3::new(2.0, 0.0, 0.0),
            Point3::new(1.0, -1.0, 0.0),
            Point3::new(1.0, 1.0, 0.0),
        ],
    );
    let minor_loop_id = match ir
        .geometry
        .faces
        .iter()
        .find(|f| f.id == minor)
        .unwrap()
        .loops
        .boundary()
        .unwrap()
    {
        cadmpeg_ir::topology::FaceBoundary::Unspecified([loop_id, ..])
        | cadmpeg_ir::topology::FaceBoundary::Classified { outer: loop_id, .. } => loop_id.clone(),
        cadmpeg_ir::topology::FaceBoundary::Unspecified(_) => panic!("expected loop"),
    };
    let minor_coedges: Vec<_> = ir
        .geometry
        .loops
        .iter()
        .find(|l| l.id == minor_loop_id)
        .unwrap()
        .coedges()
        .to_vec();
    let minor_loop_mut = ir
        .geometry
        .loops
        .iter_mut()
        .find(|l| l.id == minor_loop_id)
        .unwrap();
    minor_loop_mut.boundary = cadmpeg_ir::topology::LoopBoundary::Ring(
        cadmpeg_ir::topology::LoopRing::new(minor_coedges[..2].to_vec(), Vec::new()).unwrap(),
    );
    ir.geometry
        .curves
        .iter_mut()
        .find(|c| c.id.as_str() == "synthetic:test:curve#curve-minor-0")
        .unwrap()
        .geometry = circle();
    let minor_arc_edge_id = ir
        .geometry
        .coedges
        .iter()
        .find(|c| c.id == minor_coedges[0])
        .unwrap()
        .edge
        .clone();
    ir.geometry
        .edges
        .iter_mut()
        .find(|e| e.id == minor_arc_edge_id)
        .unwrap()
        .set_param_range(Some(
            ParameterInterval::new([1.5 * std::f64::consts::PI, std::f64::consts::TAU]).unwrap(),
        ));
    let minor_start_v = ir
        .geometry
        .edges
        .iter()
        .find(|e| e.id == minor_arc_edge_id)
        .unwrap()
        .start()
        .unwrap()
        .clone();
    let minor_end_v = ir
        .geometry
        .edges
        .iter()
        .find(|e| e.id == minor_arc_edge_id)
        .unwrap()
        .end()
        .unwrap()
        .clone();
    let minor_chord_edge_id = ir
        .geometry
        .coedges
        .iter()
        .find(|c| c.id == minor_coedges[1])
        .unwrap()
        .edge
        .clone();
    ir.geometry
        .edges
        .iter_mut()
        .find(|e| e.id == minor_chord_edge_id)
        .unwrap()
        .ends = Some(cadmpeg_ir::topology::EdgeEnds::new(
        minor_end_v,
        minor_start_v,
    ));

    set_shell_faces(&mut ir, &[major.clone(), minor]);
    ir.model.tessellations.push(super::mesh_from(
        "synthetic:test:tessellation#major-mesh",
        vec![
            Point3::new(-1.0, 0.25, 0.0),
            Point3::new(-0.5, 0.75, 0.0),
            Point3::new(-1.2, 0.8, 0.0),
        ],
        vec![[0, 1, 2]],
    ));
    assert_eq!(
        assign_unique_surface_owners!(&mut ir).unwrap(),
        vec!["synthetic:test:tessellation#major-mesh"]
    );
    assert_eq!(ir.model.tessellations[0].of.faces(), vec![major]);
}
