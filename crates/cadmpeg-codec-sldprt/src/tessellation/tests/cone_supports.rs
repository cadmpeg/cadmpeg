// SPDX-License-Identifier: Apache-2.0
//! Conical display support and trim bounds.

use super::{add_face, model_with_body, set_shell_faces};
use crate::tessellation::{MeshSamples, RuledRevolvedTrim};
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::tessellation::Tessellation;
use cadmpeg_test_support::ids::mint;

#[test]
fn cone_support_binds_display_list_face() {
    let mut ir = model_with_body();
    let cone = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(
        cadmpeg_ir::geometry::analytic::ConeSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            3.0,
            0.5,
            std::f64::consts::FRAC_PI_4,
        )
        .unwrap(),
    ));
    let v = 2.0;
    let local_radius = 3.0 + v * std::f64::consts::FRAC_PI_4.tan();
    let face = add_face(
        &mut ir,
        "cone",
        cone,
        [
            Point3::new(local_radius, 0.0, v),
            Point3::new(0.0, local_radius * 0.5, v),
            Point3::new(-local_radius, 0.0, v),
            Point3::new(0.0, -local_radius * 0.5, v),
        ],
    );
    set_shell_faces(&mut ir, std::slice::from_ref(&face));
    ir.model.tessellations.push(super::mesh_from(
        "synthetic:test:tessellation#cone-mesh",
        vec![
            Point3::new(local_radius, 0.0, v),
            Point3::new(0.0, local_radius * 0.5, v),
            Point3::new(-local_radius, 0.0, v),
        ],
        vec![[0, 1, 2]],
    ));

    assert_eq!(
        assign_unique_surface_owners!(&mut ir).unwrap(),
        vec!["synthetic:test:tessellation#cone-mesh"]
    );
    assert_eq!(ir.model.tessellations[0].of.faces(), vec![face]);
    assert_eq!(
        ir.model.tessellations[0].of.body().cloned(),
        Some(mint::<BodyId>("synthetic:test:body#body"))
    );
}

#[test]
fn cone_chordal_display_list_uses_analytic_normal_for_ownership() {
    let mut ir = model_with_body();
    let cone = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(
        cadmpeg_ir::geometry::analytic::ConeSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            3.0,
            0.5,
            std::f64::consts::FRAC_PI_4,
        )
        .unwrap(),
    ));
    let axial = 2.0;
    let surface_radius = 3.0 + axial * std::f64::consts::FRAC_PI_4.tan();
    let face = add_face(
        &mut ir,
        "cone-cache",
        cone.clone(),
        [
            Point3::new(surface_radius, 0.0, axial),
            Point3::new(0.0, surface_radius * 0.5, axial),
            Point3::new(-surface_radius, 0.0, axial),
            Point3::new(0.0, -surface_radius * 0.5, axial),
        ],
    );
    set_shell_faces(&mut ir, std::slice::from_ref(&face));
    let cache_radius = surface_radius - 0.1;
    let vertices = vec![
        Point3::new(cache_radius, 0.0, axial),
        Point3::new(0.0, cache_radius * 0.5, axial),
        Point3::new(-cache_radius, 0.0, axial),
    ];
    let normals = Some(
        vertices
            .iter()
            .map(|point| {
                let normal = cone.solved().expect("solved cone").normal_at(*point);
                *normal.expect("normal").as_raw()
            })
            .collect(),
    );
    ir.model.tessellations.push(
        Tessellation::new(
            mint::<cadmpeg_ir::tessellation::TessellationId>(
                "synthetic:test:tessellation#cone-cache-mesh",
            ),
            cadmpeg_ir::tessellation::TessellationMesh::from_list_lanes(
                vertices,
                vec![[0, 1, 2]],
                normals,
            )
            .expect("normals cover the mesh"),
            Vec::new(),
        )
        .expect("valid tessellation"),
    );

    assert_eq!(
        assign_unique_surface_owners!(&mut ir).unwrap(),
        vec!["synthetic:test:tessellation#cone-cache-mesh"]
    );
    assert_eq!(ir.model.tessellations[0].of.faces(), vec![face]);
    assert_eq!(
        ir.model.tessellations[0].of.body().cloned(),
        Some(mint::<BodyId>("synthetic:test:body#body"))
    );
    let deflection = 0.1 * std::f64::consts::FRAC_1_SQRT_2;
    assert!(ir.model.tessellations[0]
        .chordal_deflection()
        .is_some_and(|measured| (measured.get() - deflection).abs() <= 1e-9));
}

#[test]
fn conical_trim_uses_scaled_angular_coordinate() {
    let trim = RuledRevolvedTrim {
        origin: Point3::new(0.0, 0.0, 0.0),
        frame: cadmpeg_ir::units::OrthonormalFrame3::new(
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
        radius: 3.0,
        ratio: cadmpeg_ir::scalar::PositiveReal::new(0.5).unwrap(),
        slope: 1.0,
        min_axial: 0.0,
        max_axial: 2.0,
        angular_start: 0.0,
        angular_span: std::f64::consts::FRAC_PI_2,
    };
    let mesh = |point: Point3, id: &str| super::mesh_from(id, vec![point], Vec::new());
    let point_at = |angle: f64| {
        let local_radius = 4.0;
        Point3::new(
            local_radius * angle.cos(),
            local_radius * trim.ratio.get() * angle.sin(),
            1.0,
        )
    };

    assert!(trim.contains_mesh(
        &MeshSamples::of(&mesh(
            point_at(std::f64::consts::FRAC_PI_4),
            "synthetic:test:tessellation#inside"
        )),
        cadmpeg_ir::transform::Transform::identity(),
        0.0,
    ));
    assert!(!trim.contains_mesh(
        &MeshSamples::of(&mesh(
            point_at(3.0 * std::f64::consts::FRAC_PI_4),
            "synthetic:test:tessellation#outside"
        )),
        cadmpeg_ir::transform::Transform::identity(),
        0.0,
    ));
}

#[test]
fn conical_face_with_generator_line_retains_trim() {
    let mut ir = model_with_body();
    let half_angle = std::f64::consts::FRAC_PI_4;
    let cone = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(
        cadmpeg_ir::geometry::analytic::ConeSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            3.0,
            1.0,
            half_angle,
        )
        .unwrap(),
    ));
    let r_top = 3.0 + 2.0 * half_angle.tan();
    let first = add_face(
        &mut ir,
        "cone-gen-a",
        cone.clone(),
        [
            Point3::new(3.0, 0.0, 0.0),
            Point3::new(r_top, 0.0, 2.0),
            Point3::new(0.0, r_top, 2.0),
            Point3::new(0.0, 3.0, 0.0),
        ],
    );
    let second = add_face(
        &mut ir,
        "cone-gen-b",
        cone,
        [
            Point3::new(-3.0, 0.0, 0.0),
            Point3::new(-r_top, 0.0, 2.0),
            Point3::new(0.0, -r_top, 2.0),
            Point3::new(0.0, -3.0, 0.0),
        ],
    );
    for prefix in ["cone-gen-a", "cone-gen-b"] {
        for (edge_idx, z, radius) in [(1, 2.0, r_top), (3, 0.0, 3.0)] {
            let curve_id = format!("synthetic:test:curve#curve-{prefix}-{edge_idx}");
            ir.geometry
                .curves
                .iter_mut()
                .find(|c| c.id.as_str() == curve_id)
                .unwrap()
                .geometry = cadmpeg_ir::geometry::CurveGeometry::Solved(
                cadmpeg_ir::geometry::SolvedCurveGeometry::Circle(
                    cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
                        Point3::new(0.0, 0.0, z),
                        Vector3::new(0.0, 0.0, 1.0),
                        Vector3::new(1.0, 0.0, 0.0),
                        radius,
                    )
                    .unwrap(),
                ),
            );
        }
    }
    set_shell_faces(&mut ir, &[first.clone(), second]);
    let r_mid = 3.0 + 1.0 * half_angle.tan();
    let c = std::f64::consts::FRAC_PI_4.cos();
    let s = std::f64::consts::FRAC_PI_4.sin();
    ir.model.tessellations.push(super::mesh_from(
        "synthetic:test:tessellation#cone-gen-mesh",
        vec![
            Point3::new(r_mid * c, r_mid * s, 1.0),
            Point3::new(r_mid * (0.2f64).cos(), r_mid * (0.2f64).sin(), 1.0),
            Point3::new(r_mid * (1.2f64).cos(), r_mid * (1.2f64).sin(), 1.0),
        ],
        vec![[0, 1, 2]],
    ));
    assert_eq!(
        assign_unique_surface_owners!(&mut ir).unwrap(),
        vec!["synthetic:test:tessellation#cone-gen-mesh"]
    );
    assert_eq!(ir.model.tessellations[0].of.faces(), vec![first]);
}

#[test]
fn major_cylinder_face_uses_arc_parameter_range() {
    use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
    use cadmpeg_ir::topology::ParameterInterval;
    let mut ir = model_with_body();
    let cylinder = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
        cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            2.0,
        )
        .unwrap(),
    ));
    let arc_curve = |z: f64| {
        CurveGeometry::Solved(SolvedCurveGeometry::Circle(
            cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
                Point3::new(0.0, 0.0, z),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                2.0,
            )
            .unwrap(),
        ))
    };
    let major = add_face(
        &mut ir,
        "cyl-major",
        cylinder.clone(),
        [
            Point3::new(2.0, 0.0, 0.0),
            Point3::new(0.0, -2.0, 0.0),
            Point3::new(0.0, -2.0, 2.0),
            Point3::new(2.0, 0.0, 2.0),
        ],
    );
    let minor = add_face(
        &mut ir,
        "cyl-minor",
        cylinder,
        [
            Point3::new(0.0, -2.0, 0.0),
            Point3::new(2.0, 0.0, 0.0),
            Point3::new(2.0, 0.0, 2.0),
            Point3::new(0.0, -2.0, 2.0),
        ],
    );
    for (prefix, range) in [
        ("cyl-major", [0.0, 1.5 * std::f64::consts::PI]),
        (
            "cyl-minor",
            [1.5 * std::f64::consts::PI, std::f64::consts::TAU],
        ),
    ] {
        for (edge_idx, z) in [(0, 0.0), (2, 2.0)] {
            let curve_id = format!("synthetic:test:curve#curve-{prefix}-{edge_idx}");
            ir.geometry
                .curves
                .iter_mut()
                .find(|c| c.id.as_str() == curve_id)
                .unwrap()
                .geometry = arc_curve(z);
            let edge_id = format!("synthetic:test:edge#edge-{prefix}-{edge_idx}");
            ir.geometry
                .edges
                .iter_mut()
                .find(|e| e.id.as_str() == edge_id)
                .unwrap()
                .set_param_range(Some(ParameterInterval::new(range).unwrap()));
            if edge_idx == 2 {
                let coedge_id = format!("synthetic:test:coedge#coedge-{prefix}-2");
                ir.geometry
                    .coedges
                    .iter_mut()
                    .find(|c| c.id.as_str() == coedge_id)
                    .unwrap()
                    .sense = cadmpeg_ir::topology::Sense::Reversed;
                let edge = ir
                    .geometry
                    .edges
                    .iter_mut()
                    .find(|e| e.id.as_str() == edge_id)
                    .unwrap();
                let ends = edge.ends.as_ref().unwrap();
                edge.ends = Some(cadmpeg_ir::topology::EdgeEnds::new(
                    ends.end.clone(),
                    ends.start.clone(),
                ));
            }
        }
    }
    set_shell_faces(&mut ir, &[major.clone(), minor]);
    ir.model.tessellations.push(super::mesh_from(
        "synthetic:test:tessellation#cyl-major-mesh",
        vec![
            Point3::new(-2.0, 0.0, 1.0),
            Point3::new(-2.0 * (0.1f64).cos(), 2.0 * (0.1f64).sin(), 1.0),
            Point3::new(-2.0 * (0.2f64).cos(), -2.0 * (0.2f64).sin(), 1.0),
        ],
        vec![[0, 1, 2]],
    ));
    assert_eq!(
        assign_unique_surface_owners!(&mut ir).unwrap(),
        vec!["synthetic:test:tessellation#cyl-major-mesh"]
    );
    assert_eq!(ir.model.tessellations[0].of.faces(), vec![major]);
}
