use crate::native::attach::feature_projection::hole_body_projection;
use crate::native::attach::feature_projection::simple_hole_chamfers;
use crate::native::attach::feature_projection::HoleGeometry;
use crate::native::attach::tests::hole_diameters_for_operations;
use crate::native::attach::tests::simple_hole_diameters;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::geometry::SurfaceGeometry;
use cadmpeg_test_support::ids::mint;

#[test]
fn nx_hole_geometry_projection_requires_complete_through_bore_partitions() {
    use crate::native::features::holes::FeatureSimpleHoleConstructionGroup;
    use crate::native::features::holes::FeatureSimpleHoleTemplate;
    use crate::native::features::holes::SimpleHoleEndTreatment;
    use crate::native::features::holes::SimpleHoleExtent;
    use crate::native::features::holes::SimpleHoleFamily;
    use crate::native::features::holes::SimpleHoleForm;
    use crate::native::operation::{ChamferSize, HolePosition};
    use cadmpeg_ir::brep::Topology;
    use cadmpeg_ir::document::CadIr;
    use cadmpeg_ir::geometry::{Curve, CurveGeometry, SolvedCurveGeometry, Surface};
    use cadmpeg_ir::ids::{
        BodyId, CoedgeId, CurveId, EdgeId, FaceId, LoopId, RegionId, ShellId, SurfaceId, VertexId,
    };
    use cadmpeg_ir::math::{Point3, Vector3};

    use cadmpeg_ir::topology::{Body, BodyKind, Coedge, Edge, Face, Region, Sense, Shell};
    use cadmpeg_ir::SourceObjectAssociation;

    crate::test_support::with_decode_context(|default_ctx| {
        let operations = ["hole-a".to_string(), "hole-b".to_string()];
        let templates = operations
            .iter()
            .map(|operation| FeatureSimpleHoleTemplate {
                id: format!("template-{operation}"),
                operation_label: operation.clone(),
                payload_string: format!("string-{operation}"),
                family: SimpleHoleFamily::GeneralHole,
                form: SimpleHoleForm::Simple,
                extent: SimpleHoleExtent::Through,
                start_treatment: SimpleHoleEndTreatment::Chamfer,
                end_treatment: SimpleHoleEndTreatment::Chamfer,
            })
            .collect::<Vec<_>>();
        let group = FeatureSimpleHoleConstructionGroup {
            id: "group".into(),
            first_data_blocks: ["a".into(), "b".into()],
            second_data_blocks: ["c".into(), "d".into()],
            members: crate::native::features::holes::SimpleHoleConstructionMembers::new(vec![
                crate::native::features::holes::FeatureSimpleHoleConstructionMember {
                    operation_label: operations[0].clone(),
                    scalar_lane: "lane-a".into(),
                    block_reference: "refs-a".into(),
                },
                crate::native::features::holes::FeatureSimpleHoleConstructionMember {
                    operation_label: operations[1].clone(),
                    scalar_lane: "lane-b".into(),
                    block_reference: "refs-b".into(),
                },
            ])
            .unwrap(),
        };
        let mut geometry = Topology::default();
        for ordinal in 0..2 {
            let surface = SurfaceId::mint(format!("test:model:entity#surface-{ordinal}"))
                .expect("identity grammar");
            geometry.surfaces.push(Surface {
                source_object: None::<SourceObjectAssociation>,
                ..Surface::new(
                    surface.clone(),
                    SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
                        cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
                            Point3::new(f64::from(ordinal), 0.0, 0.0),
                            Vector3::new(0.0, 1.0, 0.0),
                            Vector3::new(1.0, 0.0, 0.0),
                            2.55,
                        )
                        .unwrap(),
                    )),
                )
            });
            geometry.faces.push(Face::new(
                FaceId::mint(format!("test:model:entity#face-{ordinal}"))
                    .expect("identity grammar"),
                mint::<ShellId>("test:model:entity#shell"),
                surface,
                Sense::Reversed,
                cadmpeg_ir::topology::FaceLoops::unspecified(vec![
                    LoopId::mint(format!("test:model:entity#loop-{ordinal}-0"))
                        .expect("identity grammar"),
                    LoopId::mint(format!("test:model:entity#loop-{ordinal}-1"))
                        .expect("identity grammar"),
                ]),
            ));
            for boundary in 0..2 {
                let loop_id = LoopId::mint(format!("test:model:entity#loop-{ordinal}-{boundary}"))
                    .expect("identity grammar");
                let curve =
                    CurveId::mint(format!("test:model:entity#bore-curve-{ordinal}-{boundary}"))
                        .expect("identity grammar");
                let edge =
                    EdgeId::mint(format!("test:model:entity#bore-edge-{ordinal}-{boundary}"))
                        .expect("identity grammar");
                let coedge = CoedgeId::mint(format!(
                    "test:model:entity#bore-coedge-{ordinal}-{boundary}"
                ))
                .expect("identity grammar");
                geometry.curves.push(Curve::new(
                    curve.clone(),
                    CurveGeometry::Solved(SolvedCurveGeometry::Circle(
                        cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
                            Point3::new(f64::from(ordinal), f64::from(boundary), 0.0),
                            Vector3::new(0.0, 1.0, 0.0),
                            Vector3::new(1.0, 0.0, 0.0),
                            2.55,
                        )
                        .unwrap(),
                    )),
                ));
                geometry.edges.push(Edge {
                    ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
                        mint::<VertexId>("test:model:entity#vertex"),
                        mint::<VertexId>("test:model:entity#vertex"),
                    )),
                    ..Edge::new(
                        edge.clone(),
                        cadmpeg_ir::topology::EdgeCarrier::unbounded(Some(curve)),
                    )
                });
                geometry.coedges.push(Coedge::new(
                    coedge.clone(),
                    loop_id,
                    edge,
                    coedge,
                    Sense::Forward,
                ));
            }
        }
        let body = mint::<BodyId>("test:model:entity#body");
        geometry
            .bodies
            .push(Body::new(body.clone(), BodyKind::Solid));
        geometry.regions.push(Region::new(
            mint::<RegionId>("test:model:entity#region"),
            body.clone(),
            vec![mint::<ShellId>("test:model:entity#shell")],
        ));
        geometry.shells.push(Shell::new(
            mint::<ShellId>("test:model:entity#shell"),
            mint::<RegionId>("test:model:entity#region"),
        ));
        let mut ir = CadIr::empty();
        ir.geometry = geometry;

        ({
            let outputs = std::collections::BTreeMap::from([
                ("hole-a".to_string(), vec![body.clone()]),
                ("hole-b".to_string(), vec![body]),
            ]);
            let inferred = hole_body_projection(
                &HoleGeometry::new(&ir),
                &operations,
                &std::collections::BTreeMap::new(),
            );
            assert_eq!(inferred.outputs, outputs);
            assert_eq!(
                simple_hole_diameters(&ir, &templates, std::slice::from_ref(&group), &outputs,),
                std::collections::BTreeMap::from([
                    (
                        "hole-a".into(),
                        cadmpeg_ir::scalar::Length::new(5.1).unwrap()
                    ),
                    (
                        "hole-b".into(),
                        cadmpeg_ir::scalar::Length::new(5.1).unwrap()
                    ),
                ])
            );
            assert_eq!(
                simple_hole_diameters(&ir, &templates, &[], &outputs),
                std::collections::BTreeMap::from([
                    (
                        "hole-a".into(),
                        cadmpeg_ir::scalar::Length::new(5.1).unwrap()
                    ),
                    (
                        "hole-b".into(),
                        cadmpeg_ir::scalar::Length::new(5.1).unwrap()
                    ),
                ])
            );
            assert_eq!(
                hole_diameters_for_operations(&ir, &operations, &outputs),
                std::collections::BTreeMap::from([
                    (
                        "hole-a".into(),
                        cadmpeg_ir::scalar::Length::new(5.1).unwrap()
                    ),
                    (
                        "hole-b".into(),
                        cadmpeg_ir::scalar::Length::new(5.1).unwrap()
                    ),
                ])
            );
            assert!(
                hole_body_projection(&HoleGeometry::new(&ir), &operations, &outputs)
                    .placements
                    .is_empty()
            );
            assert!(hole_body_projection(
                &HoleGeometry::new(&ir),
                &operations,
                &std::collections::BTreeMap::new()
            )
            .placements
            .is_empty());
            let mut single_hole = ir.clone();
            let kept = mint::<FaceId>("test:model:entity#face-1");
            single_hole.geometry.faces.retain(|face| face.id == kept);
            let single_operation = [operations[1].clone()];
            let single_output = std::collections::BTreeMap::from([(
                operations[1].clone(),
                outputs[&operations[1]].clone(),
            )]);
            assert_eq!(
                hole_body_projection(
                    &HoleGeometry::new(&single_hole),
                    &single_operation,
                    &single_output
                )
                .placements,
                std::collections::BTreeMap::from([(
                    operations[1].clone(),
                    HolePosition::Axis {
                        origin: cadmpeg_ir::scalar::FinitePoint3::new(Point3::new(1.0, 0.0, 0.0))
                            .unwrap(),
                        axis: cadmpeg_ir::scalar::NonzeroVector3::new(Vector3::new(0.0, 1.0, 0.0))
                            .unwrap(),
                    },
                )])
            );
            let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder_surface)) =
                &mut single_hole.geometry.surfaces[1].geometry
            else {
                panic!("unexpected branch")
            };
            let origin = cylinder_surface.origin();
            let axis = cylinder_surface.frame().axis().as_raw();
            let ref_direction = cylinder_surface.frame().reference().as_raw();
            let radius = cylinder_surface.radius().get();
            let mut origin = *origin;
            origin.y = 91.0;
            *cylinder_surface = cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
                origin,
                *axis,
                *ref_direction,
                radius,
            )
            .unwrap();
            assert_eq!(
                hole_body_projection(
                    &HoleGeometry::new(&single_hole),
                    &single_operation,
                    &single_output
                )
                .placements,
                std::collections::BTreeMap::from([(
                    operations[1].clone(),
                    HolePosition::Axis {
                        origin: cadmpeg_ir::scalar::FinitePoint3::new(Point3::new(1.0, 0.0, 0.0))
                            .unwrap(),
                        axis: cadmpeg_ir::scalar::NonzeroVector3::new(Vector3::new(0.0, 1.0, 0.0))
                            .unwrap(),
                    },
                )])
            );
            let mut opposite_axis = single_hole.clone();
            let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder_surface)) =
                &mut opposite_axis.geometry.surfaces[1].geometry
            else {
                panic!("unexpected branch")
            };
            let origin = cylinder_surface.origin();
            let ref_direction = cylinder_surface.frame().reference().as_raw();
            let radius = cylinder_surface.radius().get();

            let axis = Vector3::new(0.0, -1.0, 0.0);
            *cylinder_surface = cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
                *origin,
                axis,
                *ref_direction,
                radius,
            )
            .unwrap();
            for curve in opposite_axis.geometry.curves.iter_mut().filter(|curve| {
                curve
                    .id
                    .as_str()
                    .starts_with("test:model:entity#bore-curve-1-")
            }) {
                let CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle_curve)) =
                    &mut curve.geometry
                else {
                    panic!("unexpected branch")
                };
                let center = circle_curve.center().get();
                let ref_direction = circle_curve.frame().reference().as_raw();
                let radius = circle_curve.radius().get();

                let axis = Vector3::new(0.0, -1.0, 0.0);
                *circle_curve = cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
                    center,
                    axis,
                    *ref_direction,
                    radius,
                )
                .unwrap();
            }
            assert_eq!(
                hole_body_projection(
                    &HoleGeometry::new(&opposite_axis),
                    &single_operation,
                    &single_output
                )
                .placements,
                std::collections::BTreeMap::from([(
                    operations[1].clone(),
                    HolePosition::Axis {
                        origin: cadmpeg_ir::scalar::FinitePoint3::new(Point3::new(1.0, 0.0, 0.0))
                            .unwrap(),
                        axis: cadmpeg_ir::scalar::NonzeroVector3::new(Vector3::new(0.0, 1.0, 0.0))
                            .unwrap(),
                    },
                )])
            );
            let mut different_radii = ir.clone();
            let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder_surface)) =
                &mut different_radii.geometry.surfaces[1].geometry
            else {
                panic!("unexpected branch")
            };
            let origin = cylinder_surface.origin();
            let axis = cylinder_surface.frame().axis().as_raw();
            let ref_direction = cylinder_surface.frame().reference().as_raw();

            let radius = 3.1;
            *cylinder_surface = cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
                *origin,
                *axis,
                *ref_direction,
                radius,
            )
            .unwrap();
            for curve in different_radii.geometry.curves.iter_mut().filter(|curve| {
                curve
                    .id
                    .as_str()
                    .starts_with("test:model:entity#bore-curve-1-")
            }) {
                let CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle_curve)) =
                    &mut curve.geometry
                else {
                    panic!("unexpected branch")
                };
                let center = circle_curve.center().get();
                let axis = circle_curve.frame().axis().as_raw();
                let ref_direction = circle_curve.frame().reference().as_raw();

                let radius = 3.1;
                *circle_curve = cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
                    center,
                    *axis,
                    *ref_direction,
                    radius,
                )
                .unwrap();
            }
            assert!(
                hole_diameters_for_operations(&different_radii, &operations, &outputs,).is_empty()
            );
            assert!(hole_body_projection(
                &HoleGeometry::new(&different_radii),
                &operations,
                &std::collections::BTreeMap::new()
            )
            .diameters
            .is_empty());
            let unresolved_primary =
                std::collections::BTreeMap::from([(operations[0].clone(), Vec::<BodyId>::new())]);
            assert!(hole_body_projection(
                &HoleGeometry::new(&ir),
                std::slice::from_ref(&operations[0]),
                &unresolved_primary
            )
            .diameters
            .is_empty());
            assert_eq!(
                simple_hole_diameters(
                    &ir,
                    &templates,
                    std::slice::from_ref(&group),
                    &std::collections::BTreeMap::new(),
                ),
                std::collections::BTreeMap::from([
                    (
                        "hole-a".into(),
                        cadmpeg_ir::scalar::Length::new(5.1).unwrap()
                    ),
                    (
                        "hole-b".into(),
                        cadmpeg_ir::scalar::Length::new(5.1).unwrap()
                    ),
                ])
            );
            assert!(hole_diameters_for_operations(
                &ir,
                &[operations[0].clone(), operations[0].clone()],
                &outputs,
            )
            .is_empty());
            let mut invalid_boundary = ir.clone();
            let CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle_curve)) =
                &mut invalid_boundary.geometry.curves[0].geometry
            else {
                panic!("unexpected branch")
            };
            let center = circle_curve.center().get();
            let axis = circle_curve.frame().axis().as_raw();
            let ref_direction = circle_curve.frame().reference().as_raw();
            let radius = circle_curve.radius().get();
            let mut radius = radius;
            radius += 0.1;
            *circle_curve = cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
                center,
                *axis,
                *ref_direction,
                radius,
            )
            .unwrap();
            assert!(
                hole_diameters_for_operations(&invalid_boundary, &operations, &outputs,).is_empty()
            );
            let mut coincident_boundaries = ir.clone();
            let CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle_curve)) =
                &mut coincident_boundaries.geometry.curves[1].geometry
            else {
                panic!("unexpected branch")
            };
            let center = circle_curve.center().get();
            let axis = circle_curve.frame().axis().as_raw();
            let ref_direction = circle_curve.frame().reference().as_raw();
            let radius = circle_curve.radius().get();
            let mut center = center;
            center.y = 0.0;
            *circle_curve = cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
                center,
                *axis,
                *ref_direction,
                radius,
            )
            .unwrap();
            assert!(
                hole_diameters_for_operations(&coincident_boundaries, &operations, &outputs,)
                    .is_empty()
            );
            let mut nonparallel = single_hole.clone();
            let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder_surface)) =
                &mut nonparallel.geometry.surfaces[1].geometry
            else {
                panic!("unexpected branch")
            };
            let origin = cylinder_surface.origin();
            let ref_direction = cylinder_surface.frame().reference().as_raw();
            let radius = cylinder_surface.radius().get();

            let axis = Vector3::new(0.0, 0.0, 1.0);
            *cylinder_surface = cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
                *origin,
                axis,
                *ref_direction,
                radius,
            )
            .unwrap();
            assert!(hole_body_projection(
                &HoleGeometry::new(&nonparallel),
                &single_operation,
                &single_output
            )
            .placements
            .is_empty());
            let mut sheet = ir.clone();
            sheet.geometry.bodies[0].kind = BodyKind::Sheet;
            assert!(hole_diameters_for_operations(&sheet, &operations, &outputs).is_empty());
            let mut disconnected = ir.clone();
            disconnected.geometry.regions.push(Region::new(
                mint::<RegionId>("test:model:entity#second-region"),
                disconnected.geometry.bodies[0].id.clone(),
                Vec::new(),
            ));
            assert!(hole_diameters_for_operations(&disconnected, &operations, &outputs).is_empty());
            let mut shared_carrier = ir.clone();
            shared_carrier.geometry.faces.push(Face::new(
                mint::<FaceId>("test:model:entity#unowned-shared-cylinder-face"),
                mint::<ShellId>("test:model:entity#unowned-shell"),
                mint::<SurfaceId>("test:model:entity#surface-0"),
                Sense::Reversed,
                cadmpeg_ir::topology::FaceLoops::unspecified(vec![
                    mint::<LoopId>("test:model:entity#unowned-loop-a"),
                    mint::<LoopId>("test:model:entity#unowned-loop-b"),
                ]),
            ));
            assert_eq!(
                simple_hole_diameters(
                    &shared_carrier,
                    &templates,
                    std::slice::from_ref(&group),
                    &outputs,
                ),
                simple_hole_diameters(&ir, &templates, std::slice::from_ref(&group), &outputs,)
            );

            let mut distinct = ir.clone();
            distinct.geometry.bodies.push(Body::new(
                mint::<BodyId>("test:model:entity#second-body"),
                BodyKind::Solid,
            ));
            distinct.geometry.regions.push(Region::new(
                mint::<RegionId>("test:model:entity#second-region"),
                mint::<BodyId>("test:model:entity#second-body"),
                vec![mint::<ShellId>("test:model:entity#second-shell")],
            ));
            distinct.geometry.shells.push(Shell::new(
                mint::<ShellId>("test:model:entity#second-shell"),
                mint::<RegionId>("test:model:entity#second-region"),
            ));
            distinct.geometry.faces[1].shell = mint::<ShellId>("test:model:entity#second-shell");
            let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder_surface)) =
                &mut distinct.geometry.surfaces[1].geometry
            else {
                panic!("unexpected branch")
            };
            let origin = cylinder_surface.origin();
            let axis = cylinder_surface.frame().axis().as_raw();
            let ref_direction = cylinder_surface.frame().reference().as_raw();

            let radius = 3.0;
            *cylinder_surface = cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
                *origin,
                *axis,
                *ref_direction,
                radius,
            )
            .unwrap();
            for curve in distinct.geometry.curves.iter_mut().filter(|curve| {
                curve
                    .id
                    .as_str()
                    .starts_with("test:model:entity#bore-curve-1-")
            }) {
                let CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle_curve)) =
                    &mut curve.geometry
                else {
                    panic!("unexpected branch")
                };
                let center = circle_curve.center().get();
                let axis = circle_curve.frame().axis().as_raw();
                let ref_direction = circle_curve.frame().reference().as_raw();

                let radius = 3.0;
                *circle_curve = cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
                    center,
                    *axis,
                    *ref_direction,
                    radius,
                )
                .unwrap();
            }
            let distinct_outputs = std::collections::BTreeMap::from([
                (
                    "hole-a".to_string(),
                    vec![mint::<BodyId>("test:model:entity#body")],
                ),
                (
                    "hole-b".to_string(),
                    vec![mint::<BodyId>("test:model:entity#second-body")],
                ),
            ]);
            let one_without_body = std::collections::BTreeMap::from([
                ("hole-a".to_string(), distinct_outputs["hole-a"].clone()),
                (
                    "hole-b".to_string(),
                    vec![mint::<BodyId>("test:model:entity#absent")],
                ),
            ]);
            let partial = hole_body_projection(
                &HoleGeometry::new(&distinct),
                &operations,
                &one_without_body,
            );
            assert!(partial.outputs.is_empty());
            assert!(partial.diameters.is_empty());
            assert_eq!(
                partial.placements.keys().collect::<Vec<_>>(),
                [&operations[0]]
            );
            assert_eq!(
                simple_hole_diameters(
                    &distinct,
                    &templates,
                    std::slice::from_ref(&group),
                    &distinct_outputs,
                ),
                std::collections::BTreeMap::from([
                    (
                        "hole-a".into(),
                        cadmpeg_ir::scalar::Length::new(5.1).unwrap()
                    ),
                    (
                        "hole-b".into(),
                        cadmpeg_ir::scalar::Length::new(6.0).unwrap()
                    ),
                ])
            );
            assert_eq!(
                hole_diameters_for_operations(&distinct, &operations, &distinct_outputs,),
                std::collections::BTreeMap::from([
                    (
                        "hole-a".into(),
                        cadmpeg_ir::scalar::Length::new(5.1).unwrap()
                    ),
                    (
                        "hole-b".into(),
                        cadmpeg_ir::scalar::Length::new(6.0).unwrap()
                    ),
                ])
            );
            assert!(hole_diameters_for_operations(
                &distinct,
                &operations,
                &std::collections::BTreeMap::new(),
            )
            .is_empty());
            assert!(hole_diameters_for_operations(
                &ir,
                &operations,
                &std::collections::BTreeMap::from([(
                    "hole-a".to_string(),
                    vec![mint::<BodyId>("test:model:entity#body")],
                )]),
            )
            .is_empty());

            let mut chamfered = ir.clone();
            for bore in 0..2 {
                for end in 0..2 {
                    let surface = SurfaceId::mint(format!("test:model:entity#cone-{bore}-{end}"))
                        .expect("identity grammar");
                    let face = FaceId::mint(format!("test:model:entity#cone-face-{bore}-{end}"))
                        .expect("identity grammar");
                    let loops = [
                        LoopId::mint(format!("test:model:entity#cone-loop-{bore}-{end}-inner"))
                            .expect("identity grammar"),
                        LoopId::mint(format!("test:model:entity#cone-loop-{bore}-{end}-outer"))
                            .expect("identity grammar"),
                    ];
                    chamfered.geometry.surfaces.push(Surface::new(
                        surface.clone(),
                        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(
                            cadmpeg_ir::geometry::analytic::ConeSurface::try_new(
                                Point3::new(f64::from(bore), f64::from(end), 0.0),
                                Vector3::new(0.0, if end == 0 { 1.0 } else { -1.0 }, 0.0),
                                Vector3::new(1.0, 0.0, 0.0),
                                0.0,
                                1.0,
                                std::f64::consts::FRAC_PI_4,
                            )
                            .unwrap(),
                        )),
                    ));
                    chamfered.geometry.faces.push(Face::new(
                        face,
                        mint::<ShellId>("test:model:entity#shell"),
                        surface,
                        Sense::Reversed,
                        cadmpeg_ir::topology::FaceLoops::unspecified(loops.to_vec()),
                    ));
                    for (boundary, (loop_id, radius)) in
                        loops.into_iter().zip([2.55, 3.55]).enumerate()
                    {
                        let curve = CurveId::mint(format!(
                            "test:model:entity#cone-curve-{bore}-{end}-{boundary}"
                        ))
                        .expect("identity grammar");
                        let edge = EdgeId::mint(format!(
                            "test:model:entity#cone-edge-{bore}-{end}-{boundary}"
                        ))
                        .expect("identity grammar");
                        let coedge = CoedgeId::mint(format!(
                            "test:model:entity#cone-coedge-{bore}-{end}-{boundary}"
                        ))
                        .expect("identity grammar");
                        chamfered.geometry.curves.push(Curve::new(
                            curve.clone(),
                            CurveGeometry::Solved(SolvedCurveGeometry::Circle(
                                cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
                                    Point3::new(f64::from(bore), f64::from(end), 0.0),
                                    Vector3::new(0.0, 1.0, 0.0),
                                    Vector3::new(1.0, 0.0, 0.0),
                                    radius,
                                )
                                .unwrap(),
                            )),
                        ));
                        chamfered.geometry.edges.push(Edge {
                            ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
                                mint::<VertexId>("test:model:entity#vertex"),
                                mint::<VertexId>("test:model:entity#vertex"),
                            )),
                            ..Edge::new(
                                edge.clone(),
                                cadmpeg_ir::topology::EdgeCarrier::unbounded(Some(curve)),
                            )
                        });
                        chamfered.geometry.coedges.push(Coedge::new(
                            coedge.clone(),
                            loop_id,
                            edge,
                            coedge,
                            Sense::Forward,
                        ));
                    }
                }
            }
            assert_eq!(
                simple_hole_chamfers(
                    default_ctx,
                    &HoleGeometry::new(&chamfered),
                    &templates,
                    &outputs
                )
                .unwrap(),
                std::collections::BTreeMap::from([
                    (
                        "hole-a".into(),
                        ChamferSize {
                            diameter: cadmpeg_ir::scalar::PositiveLength::new(7.1).unwrap(),
                            angle: cadmpeg_ir::scalar::InteriorAngle::new(
                                std::f64::consts::FRAC_PI_2
                            )
                            .unwrap(),
                        },
                    ),
                    (
                        "hole-b".into(),
                        ChamferSize {
                            diameter: cadmpeg_ir::scalar::PositiveLength::new(7.1).unwrap(),
                            angle: cadmpeg_ir::scalar::InteriorAngle::new(
                                std::f64::consts::FRAC_PI_2
                            )
                            .unwrap(),
                        },
                    ),
                ])
            );

            {
                assert_eq!(
                    simple_hole_chamfers(
                        default_ctx,
                        &HoleGeometry::new(&chamfered),
                        &templates,
                        &std::collections::BTreeMap::new()
                    )
                    .unwrap(),
                    simple_hole_chamfers(
                        default_ctx,
                        &HoleGeometry::new(&chamfered),
                        &templates,
                        &outputs
                    )
                    .unwrap()
                );
                // B:D07/nx-cylindrical-face-extraction#2: chamfer cone inner circle
                // differing from bore radius by roundoff within linear_tolerance still matches.
                let mut inner_roundoff = chamfered.clone();
                for curve in &mut inner_roundoff.geometry.curves {
                    if !curve.id.as_str().contains("#cone-curve-") {
                        continue;
                    }
                    let CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle)) =
                        &mut curve.geometry
                    else {
                        continue;
                    };
                    if (circle.radius().get() - 2.55).abs() < 1.0e-6 {
                        let center = circle.center().get();
                        let axis = circle.frame().axis().as_raw();
                        let ref_dir = circle.frame().reference().as_raw();
                        *circle = cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
                            center,
                            *axis,
                            *ref_dir,
                            circle.radius().get() + 1.0e-15,
                        )
                        .unwrap();
                    }
                }
                assert_eq!(
                    simple_hole_chamfers(
                        default_ctx,
                        &HoleGeometry::new(&inner_roundoff),
                        &templates,
                        &outputs
                    )
                    .unwrap()
                    .len(),
                    2,
                    "chamfer cone inner circle differing by 1e-15 must match bore radius"
                );
                let mut sheet = chamfered.clone();
                sheet.geometry.bodies[0].kind = BodyKind::Sheet;
                assert!(simple_hole_chamfers(
                    default_ctx,
                    &HoleGeometry::new(&sheet),
                    &templates,
                    &outputs
                )
                .unwrap()
                .is_empty());
                let mut unrelated = chamfered.clone();
                unrelated.geometry.surfaces.push(Surface::new(
                    mint::<SurfaceId>("test:model:entity#unrelated-cone"),
                    SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(
                        cadmpeg_ir::geometry::analytic::ConeSurface::try_new(
                            Point3::new(0.0, 0.0, 0.0),
                            Vector3::new(0.0, 1.0, 0.0),
                            Vector3::new(1.0, 0.0, 0.0),
                            0.0,
                            1.0,
                            0.0,
                        )
                        .unwrap(),
                    )),
                ));
                unrelated.geometry.faces.push(Face::new(
                    mint::<FaceId>("test:model:entity#unrelated-cone-face"),
                    mint::<ShellId>("test:model:entity#unrelated-shell"),
                    mint::<SurfaceId>("test:model:entity#unrelated-cone"),
                    Sense::Reversed,
                    cadmpeg_ir::topology::FaceLoops::unspecified(vec![
                        mint::<LoopId>("test:model:entity#unrelated-a"),
                        mint::<LoopId>("test:model:entity#unrelated-b"),
                    ]),
                ));
                assert_eq!(
                    simple_hole_chamfers(
                        default_ctx,
                        &HoleGeometry::new(&unrelated),
                        &templates,
                        &outputs
                    )
                    .unwrap(),
                    simple_hole_chamfers(
                        default_ctx,
                        &HoleGeometry::new(&chamfered),
                        &templates,
                        &outputs
                    )
                    .unwrap()
                );
                let mut unequal_chamfers = chamfered;
                let CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle_curve)) =
                    &mut unequal_chamfers
                        .geometry
                        .curves
                        .last_mut()
                        .expect("required invariant")
                        .geometry
                else {
                    panic!("unexpected branch")
                };
                let center = circle_curve.center().get();
                let axis = circle_curve.frame().axis().as_raw();
                let ref_direction = circle_curve.frame().reference().as_raw();
                let radius = circle_curve.radius().get();
                let mut radius = radius;
                radius += 0.1;
                *circle_curve = cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
                    center,
                    *axis,
                    *ref_direction,
                    radius,
                )
                .unwrap();
                assert!(simple_hole_chamfers(
                    default_ctx,
                    &HoleGeometry::new(&unequal_chamfers),
                    &templates,
                    &outputs
                )
                .unwrap()
                .is_empty());

                let mut mismatched = ir.clone();
                let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder_surface)) =
                    &mut mismatched.geometry.surfaces[1].geometry
                else {
                    panic!("unexpected branch")
                };
                let origin = cylinder_surface.origin();
                let axis = cylinder_surface.frame().axis().as_raw();
                let ref_direction = cylinder_surface.frame().reference().as_raw();

                let radius = 3.0;
                *cylinder_surface = cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
                    *origin,
                    *axis,
                    *ref_direction,
                    radius,
                )
                .unwrap();
                let groups = [group];
                assert!(
                    simple_hole_diameters(&mismatched, &templates, &groups, &outputs,).is_empty()
                );

                // B:D07/nx-cylindrical-face-extraction#2: radii differing by
                // roundoff within linear_tolerance must still agree.
                let mut roundoff = ir;
                let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder_surface)) =
                    &mut roundoff.geometry.surfaces[1].geometry
                else {
                    panic!("unexpected branch")
                };
                let origin = cylinder_surface.origin();
                let axis = cylinder_surface.frame().axis().as_raw();
                let ref_direction = cylinder_surface.frame().reference().as_raw();
                let radius = cylinder_surface.radius().get() + 1.0e-15_f64;
                *cylinder_surface = cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
                    *origin,
                    *axis,
                    *ref_direction,
                    radius,
                )
                .unwrap();
                for curve_index in [2, 3] {
                    let CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle_curve)) =
                        &mut roundoff.geometry.curves[curve_index].geometry
                    else {
                        panic!("unexpected branch")
                    };
                    let center = circle_curve.center().get();
                    let axis = circle_curve.frame().axis().as_raw();
                    let ref_direction = circle_curve.frame().reference().as_raw();
                    let radius = circle_curve.radius().get() + 1.0e-15_f64;
                    *circle_curve = cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
                        center,
                        *axis,
                        *ref_direction,
                        radius,
                    )
                    .unwrap();
                }
                assert!(
                    !simple_hole_diameters(&roundoff, &templates, &groups, &outputs).is_empty(),
                    "bore radii differing by 1e-15 must agree within linear tolerance"
                );
            }
        });
    });
}

#[test]
fn circular_loop_geometry_rejects_misalignment_above_angular_tolerance() {
    use crate::native::attach::feature_projection::{circular_loop_geometry, CarrierIndex};
    use cadmpeg_ir::document::CadIr;
    use cadmpeg_ir::geometry::{Curve, CurveGeometry, SolvedCurveGeometry};
    use cadmpeg_ir::ids::{CoedgeId, CurveId, EdgeId, LoopId};
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::topology::{Coedge, Edge, EdgeCarrier, Sense};

    let mut ir = CadIr::empty();
    let loop_id = mint::<LoopId>("test:model:entity#loop");
    let tilt = 1.0e-3_f64;
    let unit = tilt.hypot(1.0);
    let axes = [
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(tilt / unit, 0.0, 1.0 / unit),
    ];
    for (ordinal, axis) in axes.into_iter().enumerate() {
        let curve = CurveId::mint(format!("test:model:entity#c-{ordinal}")).unwrap();
        let edge = EdgeId::mint(format!("test:model:entity#e-{ordinal}")).unwrap();
        let coedge = CoedgeId::mint(format!("test:model:entity#ce-{ordinal}")).unwrap();
        ir.geometry.curves.push(Curve::new(
            curve.clone(),
            CurveGeometry::Solved(SolvedCurveGeometry::Circle(
                cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
                    Point3::new(0.0, 0.0, 0.0),
                    axis,
                    Vector3::new(0.0, 1.0, 0.0),
                    5.0,
                )
                .unwrap(),
            )),
        ));
        ir.geometry
            .edges
            .push(Edge::new(edge.clone(), EdgeCarrier::Curve(curve)));
        ir.geometry.coedges.push(Coedge::new(
            coedge.clone(),
            loop_id.clone(),
            edge,
            coedge,
            Sense::Forward,
        ));
    }
    let carriers = CarrierIndex::new(&ir);
    assert!(
        circular_loop_geometry(&carriers, &loop_id, 1.0e-6, 1.0e-6).is_none(),
        "1e-3 rad misalignment must be rejected under 1e-6 rad angular tolerance"
    );
}

#[test]
fn connected_solid_body_faces_rejects_transformed_body() {
    use crate::native::attach::feature_projection::SolidBodyIndex;
    use cadmpeg_ir::document::CadIr;
    use cadmpeg_ir::ids::{BodyId, RegionId, ShellId};
    use cadmpeg_ir::topology::{Body, BodyKind, Region, Shell};

    let mut ir = CadIr::empty();
    let body_id = mint::<BodyId>("test:model:entity#body");
    let region_id = mint::<RegionId>("test:model:entity#region");
    let shell_id = mint::<ShellId>("test:model:entity#shell");
    let body = Body {
        transform: Some(cadmpeg_ir::transform::Transform::identity()),
        ..Body::new(body_id.clone(), BodyKind::Solid)
    };
    ir.geometry.bodies.push(body);
    ir.geometry.regions.push(Region::new(
        region_id.clone(),
        body_id.clone(),
        vec![shell_id.clone()],
    ));
    ir.geometry.shells.push(Shell::new(shell_id, region_id));
    let index = SolidBodyIndex::new(&ir);
    assert!(
        index.connected_solid_body_faces(&body_id).is_none(),
        "connected_solid_body_faces must reject bodies with body.transform.is_some()"
    );
}
