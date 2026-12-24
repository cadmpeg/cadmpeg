// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::codec::write::SceneOptions;

use super::outward;

#[test]
fn an_outward_bound_does_not_lie_inside_its_value() {
    for value in [
        0.1,
        -0.1,
        1.0 / 3.0,
        -1.0 / 3.0,
        0.0,
        1e-40,
        -1e-40,
        12_345.678_9,
    ] {
        let low = outward(value, false);
        let high = outward(value, true);
        assert!(f64::from(low) <= value, "{value}");
        assert!(f64::from(high) >= value, "{value}");
    }
    assert_eq!(outward(0.5, true), 0.5);
}

/// A unit square face, `[0, 1]²` of a bilinear plane, bounded by the four
/// trim lines between `corners`, in order.
fn square_face(corners: [[f64; 2]; 4]) -> crate::brep::Brep {
    use crate::brep::{
        Brep, Catalog, FaceRecord, Form, LoopRecord, NurbsCurveRecord, NurbsSurfaceRecord,
        OrientedEdgeRecord,
    };
    let line = |from: [f64; 2], to: [f64; 2]| NurbsCurveRecord {
        order: 2,
        points: vec![from, to],
        weights: vec![1.0, 1.0],
        knots: vec![0.0, 0.0, 1.0, 1.0],
        form: Form::Open,
    };
    Brep {
        nurbs_surfaces: vec![NurbsSurfaceRecord {
            u_order: 2,
            v_order: 2,
            u_count: 2,
            v_count: 2,
            u_form: Form::Open,
            v_form: Form::Open,
            points: vec![
                [0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0],
                [1.0, 0.0, 0.0],
                [1.0, 1.0, 0.0],
            ],
            weights: vec![1.0; 4],
            u_knots: vec![0.0, 0.0, 1.0, 1.0],
            v_knots: vec![0.0, 0.0, 1.0, 1.0],
        }],
        faces: vec![FaceRecord {
            loops: vec![0],
            surface: (Catalog::Nurbs, 0),
            same_sense: true,
            id: 0,
        }],
        loops: vec![LoopRecord {
            oriented_edges: vec![0, 1, 2, 3],
            vertex: None,
            poles: Vec::new(),
        }],
        oriented_edges: (0..4)
            .map(|index| OrientedEdgeRecord {
                edge: index,
                orientation: true,
                pcurve: Some((Catalog::Nurbs, index)),
            })
            .collect(),
        nurbs_pcurves: (0..4)
            .map(|index| line(corners[index], corners[(index + 1) % 4]))
            .collect(),
        ..Brep::default()
    }
}

#[test]
fn a_loop_whose_trim_curves_join_end_to_start_joins() {
    let brep = square_face([[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]]);
    assert!(super::loops_join(&brep));
}

#[test]
fn a_loop_with_a_reversed_trim_curve_does_not_join() {
    let mut brep = square_face([[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]]);
    brep.nurbs_pcurves[1].points.reverse();
    assert!(!super::loops_join(&brep));
}

#[test]
fn a_gap_within_the_join_fraction_of_the_domain_joins() {
    let mut brep = square_face([[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]]);
    brep.nurbs_pcurves[1].points[0][1] = super::TRIM_JOIN / 2.0;
    assert!(super::loops_join(&brep));
    brep.nurbs_pcurves[1].points[0][1] = super::TRIM_JOIN * 2.0;
    assert!(!super::loops_join(&brep));
}

#[test]
fn a_loop_use_with_no_trim_curve_does_not_join() {
    let mut brep = square_face([[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]]);
    brep.oriented_edges[2].pcurve = None;
    assert!(!super::loops_join(&brep));
}

#[test]
fn a_full_turn_whose_ends_differ_by_the_period_does_not_join() {
    let mut brep = square_face([[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]]);
    brep.loops[0].oriented_edges = vec![0];
    brep.nurbs_pcurves[0].points = vec![[0.0, 0.5], [1.0, 0.5]];
    assert!(!super::loops_join(&brep));
}

#[test]
fn preparation_follows_the_requested_bodies_and_skips_arena_neighbours() {
    let source = crate::test_support::decode(
        "#usda 1.0\ndef Cube \"A\"\n{\n}\ndef Cube \"B\"\n{\n}\ndef Cube \"C\"\n{\n}\n",
    );
    let ir = source.ir();
    let [a, b, c] = ir.geometry.bodies.as_slice() else {
        panic!("three bodies");
    };
    let q = |body| super::QueuedBody {
        body,
        parent_depth: 0,
    };
    crate::test_support::with_context(&[], |ctx| {
        let mut writer = super::Writer::new(ctx, ir, "1.0", SceneOptions::DEFAULT, 1.0).unwrap();
        assert_eq!(writer.mesh_ahead(&[q(c), q(a), q(c)], 20), 3);
        assert!(writer.mesh_options.contains_key(&c.id));
        assert!(writer.mesh_options.contains_key(&a.id));
        assert!(!writer.mesh_options.contains_key(&b.id));
    });
}

#[test]
fn preparation_finishes_the_body_that_reaches_the_face_target() {
    let source = crate::test_support::decode(
        "#usda 1.0\ndef Cube \"Box\"\n{\n}\ndef Sphere \"Round\"\n{\n}\n",
    );
    let ir = source.ir();
    let [cube, sphere] = ir.geometry.bodies.as_slice() else {
        panic!("two bodies");
    };
    let q = |body| super::QueuedBody {
        body,
        parent_depth: 0,
    };
    crate::test_support::with_context(&[], |ctx| {
        let mut writer = super::Writer::new(ctx, ir, "1.0", SceneOptions::DEFAULT, 1.0).unwrap();
        // The face target counts both export and fallback faces.
        assert_eq!(writer.mesh_ahead(&[q(sphere), q(sphere), q(cube)], 2), 2);
        assert_eq!(
            writer.mesh_ahead(&[q(cube), q(sphere), q(cube), q(sphere)], 7),
            2
        );
        assert_eq!(
            writer.mesh_ahead(&[q(cube), q(sphere), q(cube), q(sphere)], 8),
            3
        );
        assert_eq!(writer.mesh_ahead(&[q(cube), q(sphere)], 1), 1);
    });
}

/// What a prepared body writes: its prims by kind, a meshed prim's
/// tessellation, and the records it leaves to each loss.
fn written(prepared: &super::Prepared<'_>) -> String {
    let prims = prepared
        .prims
        .iter()
        .map(|prim| match prim {
            super::super::Geometry::Brep(_) => "brep".to_owned(),
            super::super::Geometry::Mesh(mesh) => format!("mesh {}", mesh.id),
            super::super::Geometry::Meshed(mesh, id, triangles, props) => format!(
                "meshed {} {} {} {}",
                id,
                mesh.as_deref()
                    .map_or_else(String::new, |m| serde_json::to_string(m).unwrap()),
                triangles.len(),
                props.as_deref().map_or(0, |p| p.text.len()),
            ),
            super::super::Geometry::Patch(face, _) => format!("patch {}", face.id),
            super::super::Geometry::Wires(wires) => format!("wires {}", wires.len()),
        })
        .collect::<Vec<_>>();
    format!(
        "{} {prims:?} {:?} {:?} {:?} {:?} {}",
        prepared.body,
        prepared.breps,
        prepared.untrimmed_breps,
        prepared.pole_breps,
        prepared.faults.unmeshed,
        prepared.tessellated
    )
}

#[test]
fn batch_boundaries_do_not_change_prepared_bodies() {
    let source = crate::test_support::decode(
        "#usda 1.0\ndef Cube \"A\"\n{\n}\ndef Sphere \"B\"\n{\n}\ndef Cone \"C\"\n{\n}\ndef Cube \"D\"\n{\n}\n",
    );
    let ir = source.ir();
    let bodies: Vec<_> = ir
        .geometry
        .bodies
        .iter()
        .map(|body| super::QueuedBody {
            body,
            parent_depth: 0,
        })
        .collect();
    crate::test_support::with_context(&[], |ctx| {
        let mut one = super::Writer::new(ctx, ir, "1.0", SceneOptions::DEFAULT, 1.0).unwrap();
        let mut alone = Vec::new();
        let mut at = 0;
        while at < bodies.len() {
            at += one.mesh_ahead(&bodies[at..], 1);
            alone.extend(std::mem::take(&mut one.prepared).iter().map(written));
        }
        let mut all = super::Writer::new(ctx, ir, "1.0", SceneOptions::DEFAULT, 1.0).unwrap();
        assert_eq!(all.mesh_ahead(&bodies, usize::MAX), bodies.len());
        let together: Vec<_> = all.prepared.iter().map(written).collect();
        assert_eq!(alone.len(), bodies.len());
        assert_eq!(together, alone);
    });
}

#[test]
fn cone_sectors_share_the_apex_position_and_bound_the_normal_turn() {
    use cadmpeg_ir::index::ModelIndex;
    use cadmpeg_tessellate::Tessellator;

    let decoded = crate::test_support::decode(
        "#usda 1.0\ndef Cone \"Funnel\" {\n double radius = 2\n double height = 3\n}\n",
    );
    let ir = decoded.ir();
    let index = ModelIndex::new_model_only(ir);
    let options = super::super::brep::mesh_options(&index, &ir.geometry.bodies[0]);
    let mut tessellator = Tessellator::new(ir, options);
    let side = ir
        .geometry
        .faces
        .iter()
        .find(|face| {
            index
                .surfaces(face.surface.as_str(), cadmpeg_ir::index::StandardIndex)
                .is_some_and(|s| {
                    matches!(
                        s.geometry.solved(),
                        Some(cadmpeg_ir::geometry::SolvedSurfaceGeometry::Cone(_))
                    )
                })
        })
        .unwrap();
    let mesh = tessellator.face(&side.id).unwrap();
    assert!(!mesh.refinement_exhausted);
    assert!(mesh.triangles.len() >= 3);
    let apex = mesh.positions.last().copied().unwrap();
    for &[a, b, c] in &mesh.triangles {
        assert!([a, b, c].iter().any(|&i| mesh.positions[i] == apex));
        for (u, v) in [(a, b), (b, c), (c, a)] {
            let (x, y) = (mesh.normals[u], mesh.normals[v]);
            assert!(x.x * y.x + x.y * y.y + x.z * y.z >= options.angle.cos());
        }
    }
}

#[test]
fn parallel_mesh_ahead_prep_matches_serial_between_1t_and_8t() {
    let source = crate::test_support::decode(
        "#usda 1.0\n\
        def Cube \"A\" {}\n\
        def Sphere \"B\" {}\n\
        def Cone \"C\" {}\n\
        def Cylinder \"D\" {}\n\
        def Cube \"E\" {}\n\
        def Sphere \"F\" {}\n\
        def Cone \"G\" {}\n\
        def Cylinder \"H\" {}\n",
    );
    let ir = source.ir();
    let bodies: Vec<_> = ir
        .geometry
        .bodies
        .iter()
        .map(|body| super::QueuedBody {
            body,
            parent_depth: 0,
        })
        .collect();
    crate::test_support::with_context(&[], |ctx| {
        let mut serial = super::Writer::new(ctx, ir, "1.0", SceneOptions::DEFAULT, 1.0).unwrap();
        let serial_count = serial.mesh_ahead_with_workers(&bodies, usize::MAX, 1);
        let serial_written: Vec<_> = serial.prepared.iter().map(written).collect();

        let mut parallel = super::Writer::new(ctx, ir, "1.0", SceneOptions::DEFAULT, 1.0).unwrap();
        let parallel_count = parallel.mesh_ahead_with_workers(&bodies, usize::MAX, 8);
        let parallel_written: Vec<_> = parallel.prepared.iter().map(written).collect();

        assert_eq!(parallel_count, bodies.len());
        assert_eq!(parallel_count, serial_count);
        assert_eq!(parallel_written, serial_written);
        assert_eq!(parallel.mesh_options, serial.mesh_options);
    });
}
