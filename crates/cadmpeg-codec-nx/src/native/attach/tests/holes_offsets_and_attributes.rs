// SPDX-License-Identifier: Apache-2.0

use cadmpeg_test_support::edit;
use cadmpeg_test_support::ids::mint;

use crate::native::attach::feature_projection::blind_hole_body_projection;
use crate::native::attach::feature_projection::blind_hole_operations;
use crate::native::attach::feature_projection::counterbore_body_projection;
use crate::native::attach::feature_projection::counterbore_cylinders;
use crate::native::attach::feature_projection::counterbore_operations;
use crate::native::attach::feature_projection::cylindrical_face_witnesses;
use crate::native::attach::feature_projection::offset_surface_definition;
use crate::native::attach::feature_projection::plane_annulus_witness;
use crate::native::attach::feature_projection::thicken_definition;
use crate::native::attach::feature_projection::CarrierIndex;
use crate::native::attach::feature_projection::FeatureProjectionIndex;
use crate::native::attach::feature_projection::HoleGeometry;
use crate::native::attach::feature_projection::HoleProjection;
use crate::native::attach::feature_projection::ProjectionArenas;
use crate::native::attach::feature_projection::SolidBodyIndex;
use crate::native::attach::feature_projection::{label_definition, LabelSources};
use crate::native::operation::{
    Counterbore, Definition, FaceOperand, Hole, HoleExtent, HoleHead, HolePosition, ThickenSide,
};
use crate::test_support::test_bytes::attach_test_body_surface;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::{ProceduralSurface, SolvedSurfaceGeometry, Surface, SurfaceGeometry};
use cadmpeg_ir::ids::ProceduralSurfaceId;
use cadmpeg_ir::ids::{BodyId, SurfaceId};
use std::collections::BTreeMap;

fn insert_test_procedural_surface(
    ir: &mut cadmpeg_ir::document::CadIr,
    owner: &SurfaceId,
    procedural: ProceduralSurface,
) {
    ir.geometry.surfaces.push(Surface {
        id: owner.clone(),
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None }),
        source_object: None,
    });
    ir.geometry
        .add_procedural_surface(owner, procedural)
        .unwrap();
}

fn attach_test_body_procedural_surface(
    ir: &mut cadmpeg_ir::document::CadIr,
    body: &BodyId,
    owner: SurfaceId,
    procedural: ProceduralSurface,
) {
    insert_test_procedural_surface(ir, &owner, procedural);
    attach_test_body_surface(ir, body, owner);
}

#[test]
fn nx_blind_hole_projection_requires_a_unique_cap_and_entry_direction() {
    use crate::native::features::holes::FeatureSimpleHoleTemplate;
    use crate::native::features::holes::SimpleHoleEndTreatment;
    use crate::native::features::holes::SimpleHoleExtent;
    use crate::native::features::holes::SimpleHoleFamily;
    use crate::native::features::holes::SimpleHoleForm;
    use cadmpeg_ir::document::{CadIr, Topology};
    use cadmpeg_ir::geometry::{Curve, CurveGeometry, SolvedCurveGeometry, Surface};
    use cadmpeg_ir::ids::{
        BodyId, CoedgeId, CurveId, EdgeId, FaceId, LoopId, RegionId, ShellId, SurfaceId, VertexId,
    };
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::scalar::Length;

    use cadmpeg_ir::topology::{Body, BodyKind, Coedge, Edge, Face, Region, Sense, Shell};

    let operation = "blind".to_string();
    let template = FeatureSimpleHoleTemplate {
        id: "template-blind".into(),
        operation_label: operation.clone(),
        payload_string: "payload-blind".into(),
        family: SimpleHoleFamily::GeneralHole,
        form: SimpleHoleForm::Simple,
        extent: SimpleHoleExtent::Blind,
        start_treatment: SimpleHoleEndTreatment::None,
        end_treatment: SimpleHoleEndTreatment::None,
    };
    let mut geometry = Topology::default();
    let cylinder_surface = mint::<SurfaceId>("test:model:entity#blind-cylinder-surface");
    let cap_surface = mint::<SurfaceId>("test:model:entity#blind-cap-surface");
    geometry.surfaces.push(Surface {
        id: cylinder_surface.clone(),
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
            cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                2.0,
            )
            .unwrap(),
        )),
        source_object: None,
    });
    geometry.surfaces.push(Surface {
        id: cap_surface.clone(),
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                Point3::new(0.0, 0.0, 3.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
        )),
        source_object: None,
    });
    let (entry_loop, cylinder_cap_loop, cap_face_loop) = {
        let mut add_circle_loop =
            |loop_name: &str, edge_name: &str, center: Point3, radius: f64| {
                let loop_id = LoopId::mint(format!("test:model:entity#{loop_name}"))
                    .expect("identity grammar");
                let edge_id = EdgeId::mint(format!("test:model:entity#{edge_name}"))
                    .expect("identity grammar");
                let curve_id = CurveId::mint(format!("test:model:entity#{edge_name}-curve"))
                    .expect("identity grammar");
                if !geometry.edges.iter().any(|edge| edge.id == edge_id) {
                    geometry.curves.push(Curve {
                        parameter_range: None,
                        id: curve_id.clone(),
                        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Circle(
                            cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
                                center,
                                Vector3::new(0.0, 0.0, 1.0),
                                Vector3::new(1.0, 0.0, 0.0),
                                radius,
                            )
                            .unwrap(),
                        )),
                        source_object: None,
                    });
                    geometry.edges.push(Edge {
                        id: edge_id.clone(),
                        carrier: cadmpeg_ir::topology::EdgeCarrier::unbounded(Some(curve_id)),
                        ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
                            mint::<VertexId>("test:model:entity#vertex"),
                            mint::<VertexId>("test:model:entity#vertex"),
                        )),
                        tolerance: None,
                    });
                }
                let coedge_id = CoedgeId::mint(format!("test:model:entity#{loop_name}-coedge"))
                    .expect("identity grammar");
                geometry.coedges.push(Coedge {
                    id: coedge_id.clone(),
                    owner_loop: loop_id.clone(),
                    edge: edge_id,
                    radial_next: coedge_id,
                    sense: Sense::Forward,
                    pcurves: Vec::new(),
                    use_curve: None,
                });
                loop_id
            };
        (
            add_circle_loop(
                "blind-entry-loop",
                "blind-entry-edge",
                Point3::new(0.0, 0.0, 0.0),
                2.0,
            ),
            add_circle_loop(
                "blind-cylinder-cap-loop",
                "blind-cap-edge",
                Point3::new(0.0, 0.0, 3.0),
                2.0,
            ),
            add_circle_loop(
                "blind-cap-face-loop",
                "blind-cap-edge",
                Point3::new(0.0, 0.0, 3.0),
                2.0,
            ),
        )
    };
    let cylinder_face = mint::<FaceId>("test:model:entity#blind-cylinder-face");
    let cap_face = mint::<FaceId>("test:model:entity#blind-cap-face");
    geometry.faces.push(Face {
        id: cylinder_face.clone(),
        shell: mint::<ShellId>("test:model:entity#blind-shell"),
        surface: cylinder_surface,
        sense: Sense::Reversed,
        loops: cadmpeg_ir::topology::FaceLoops::unspecified(vec![entry_loop, cylinder_cap_loop]),
        name: None,
        color: None,
        tolerance: None,
    });
    geometry.faces.push(Face {
        id: cap_face.clone(),
        shell: mint::<ShellId>("test:model:entity#blind-shell"),
        surface: cap_surface,
        sense: Sense::Forward,
        loops: cadmpeg_ir::topology::FaceLoops::unspecified(vec![cap_face_loop]),
        name: None,
        color: None,
        tolerance: None,
    });
    let body = mint::<BodyId>("test:model:entity#blind-body");
    geometry.bodies.push(Body {
        id: body.clone(),
        kind: BodyKind::Solid,
        transform: None,
        name: None,
        color: None,
        visible: None,
        unstated: None,
    });
    geometry.regions.push(Region::new(
        mint::<RegionId>("test:model:entity#blind-region"),
        body.clone(),
        vec![mint::<ShellId>("test:model:entity#blind-shell")],
    ));
    geometry.shells.push(Shell::new(
        mint::<ShellId>("test:model:entity#blind-shell"),
        mint::<RegionId>("test:model:entity#blind-region"),
    ));
    let mut ir = CadIr::empty();
    ir.geometry = geometry;

    ({
        let operation_positions = BTreeMap::from([("blind", 0usize)]);
        assert_eq!(
            blind_hole_operations(std::slice::from_ref(&template), &operation_positions),
            Some(vec![operation.clone()]),
        );
        let outputs = BTreeMap::from([(operation.clone(), vec![body.clone()])]);
        let projection = blind_hole_body_projection(
            &HoleGeometry::new(&ir),
            std::slice::from_ref(&operation),
            &outputs,
        )
        .expect("complete blind-bore witness");
        assert_eq!(projection.outputs, outputs);
        assert_eq!(
            projection.diameters,
            BTreeMap::from([(operation.clone(), Length::new(4.0).unwrap())])
        );
        assert_eq!(
            projection.blind_depths,
            BTreeMap::from([(
                operation.clone(),
                cadmpeg_ir::scalar::NonZeroLength::new(3.0).unwrap()
            )])
        );
        assert_eq!(
            projection.placements,
            BTreeMap::from([(
                operation.clone(),
                HolePosition::Directed {
                    position: cadmpeg_ir::units::FinitePoint3::new(Point3::new(0.0, 0.0, 0.0))
                        .unwrap(),
                    direction: cadmpeg_ir::units::NonzeroVector3::new(Vector3::new(0.0, 0.0, 1.0))
                        .unwrap(),
                },
            )])
        );
        let positions = vec![HolePosition::Directed {
            position: cadmpeg_ir::units::FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).unwrap(),
            direction: cadmpeg_ir::units::NonzeroVector3::new(Vector3::new(0.0, 0.0, 1.0)).unwrap(),
        }];
        let definition = label_definition(
            "SIMPLE HOLE",
            LabelSources {
                payload_strings: &["Hole_GeneralHole_Simple_Blind"],
                hole: HoleProjection {
                    positions: positions.clone(),
                    diameter: Some(Length::new(4.0).unwrap()),
                    blind_depth: Some(cadmpeg_ir::scalar::NonZeroLength::new(3.0).unwrap()),
                    ..HoleProjection::default()
                },
                ..LabelSources::default()
            },
        );
        assert_eq!(
            definition,
            Definition::Hole(Hole {
                head: HoleHead::Plain,
                near_chamfer: None,
                far_chamfer: None,
                diameter: Some(cadmpeg_ir::scalar::PositiveLength::new(4.0).unwrap()),
                extent: Some(HoleExtent::Blind(
                    cadmpeg_ir::scalar::NonZeroLength::new(3.0).unwrap()
                )),
                positions,
                resolved: None,
            })
        );

        let mut missing_cap = ir.clone();
        let removed = mint::<FaceId>("test:model:entity#blind-cap-face");
        missing_cap.geometry.faces.retain(|face| face.id != removed);
        assert!(blind_hole_body_projection(
            &HoleGeometry::new(&missing_cap),
            std::slice::from_ref(&operation),
            &outputs
        )
        .is_none());
        let mut duplicate_cap = ir.clone();
        duplicate_cap.geometry.faces.push(Face {
            id: mint::<FaceId>("test:model:entity#blind-duplicate-cap-face"),
            shell: mint::<ShellId>("test:model:entity#blind-shell"),
            surface: mint::<SurfaceId>("test:model:entity#blind-cap-surface"),
            sense: Sense::Forward,
            loops: cadmpeg_ir::topology::FaceLoops::unspecified(vec![mint::<LoopId>(
                "test:model:entity#blind-cap-face-loop",
            )]),
            name: None,
            color: None,
            tolerance: None,
        });
        assert!(blind_hole_body_projection(
            &HoleGeometry::new(&duplicate_cap),
            std::slice::from_ref(&operation),
            &outputs
        )
        .is_none());
        let mut sheet = ir.clone();
        sheet.geometry.bodies[0].kind = BodyKind::Sheet;
        assert!(blind_hole_body_projection(
            &HoleGeometry::new(&sheet),
            std::slice::from_ref(&operation),
            &outputs
        )
        .is_none());
        assert!(blind_hole_body_projection(
            &HoleGeometry::new(&ir),
            &[operation.clone(), "second-operation".into()],
            &BTreeMap::from([
                (operation, vec![body.clone()]),
                ("second-operation".into(), vec![body]),
            ])
        )
        .is_none());
    });
}

#[test]
fn nx_counterbore_projection_requires_a_coaxial_pair_and_shoulder() {
    use crate::native::features::holes::FeatureSimpleHoleTemplate;
    use crate::native::features::holes::SimpleHoleEndTreatment;
    use crate::native::features::holes::SimpleHoleExtent;
    use crate::native::features::holes::SimpleHoleFamily;
    use crate::native::features::holes::SimpleHoleForm;
    use cadmpeg_ir::document::{CadIr, Topology};
    use cadmpeg_ir::geometry::{Curve, CurveGeometry, SolvedCurveGeometry, Surface};
    use cadmpeg_ir::ids::{
        BodyId, CoedgeId, CurveId, EdgeId, FaceId, LoopId, RegionId, ShellId, SurfaceId, VertexId,
    };
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::scalar::Length;

    use cadmpeg_ir::topology::{Body, BodyKind, Coedge, Edge, Face, Region, Sense, Shell};

    crate::test_support::with_decode_context(|default_ctx| {
        let operation = "counterbore".to_string();
        let template = FeatureSimpleHoleTemplate {
            id: "template-counterbore".into(),
            operation_label: operation.clone(),
            payload_string: "payload-counterbore".into(),
            family: SimpleHoleFamily::GeneralHole,
            form: SimpleHoleForm::Counterbored,
            extent: SimpleHoleExtent::Through,
            start_treatment: SimpleHoleEndTreatment::None,
            end_treatment: SimpleHoleEndTreatment::None,
        };
        assert_eq!(
            counterbore_operations(
                std::slice::from_ref(&template),
                &BTreeMap::from([("counterbore", 0usize)]),
            ),
            Some(vec![operation.clone()]),
        );
        let competing_template = FeatureSimpleHoleTemplate {
            form: SimpleHoleForm::Simple,
            ..template.clone()
        };
        assert!(counterbore_operations(
            &[template.clone(), competing_template],
            &BTreeMap::from([("counterbore", 0usize)]),
        )
        .is_none());
        let mut geometry = Topology::default();
        let mut add_circle_loop =
            |name: &str, shared_edge: Option<&str>, center: Point3, radius: f64| {
                let loop_id = LoopId::mint(format!("test:model:entity#{name}-loop"))
                    .expect("identity grammar");
                let edge_name = shared_edge.unwrap_or(name);
                let curve_id = CurveId::mint(format!("test:model:entity#{edge_name}-curve"))
                    .expect("identity grammar");
                let edge_id = EdgeId::mint(format!("test:model:entity#{edge_name}-edge"))
                    .expect("identity grammar");
                let coedge_id = CoedgeId::mint(format!("test:model:entity#{name}-coedge"))
                    .expect("identity grammar");
                if !geometry.edges.iter().any(|edge| edge.id == edge_id) {
                    geometry.curves.push(Curve {
                        parameter_range: None,
                        id: curve_id.clone(),
                        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Circle(
                            cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
                                center,
                                Vector3::new(0.0, 0.0, 1.0),
                                Vector3::new(1.0, 0.0, 0.0),
                                radius,
                            )
                            .unwrap(),
                        )),
                        source_object: None,
                    });
                    geometry.edges.push(Edge {
                        id: edge_id.clone(),
                        carrier: cadmpeg_ir::topology::EdgeCarrier::unbounded(Some(curve_id)),
                        ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
                            mint::<VertexId>("test:model:entity#vertex"),
                            mint::<VertexId>("test:model:entity#vertex"),
                        )),
                        tolerance: None,
                    });
                }
                geometry.coedges.push(Coedge {
                    id: coedge_id.clone(),
                    owner_loop: loop_id.clone(),
                    edge: edge_id,
                    radial_next: coedge_id,
                    sense: Sense::Forward,
                    pcurves: Vec::new(),
                    use_curve: None,
                });
                loop_id
            };
        let mut add_face = |id: &str, surface: SurfaceId, sense: Sense, loops: Vec<LoopId>| {
            geometry.faces.push(Face {
                id: FaceId::mint(format!("test:model:entity#{id}")).expect("identity grammar"),
                shell: mint::<ShellId>("test:model:entity#shell"),
                surface,
                sense,
                loops: cadmpeg_ir::topology::FaceLoops::unspecified(loops),
                name: None,
                color: None,
                tolerance: None,
            });
        };
        let bore_surface = mint::<SurfaceId>("test:model:entity#bore-surface");
        geometry.surfaces.push(Surface {
            id: bore_surface.clone(),
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
                cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                    2.0,
                )
                .unwrap(),
            )),
            source_object: None,
        });
        let bore_loops = vec![
            add_circle_loop("bore-entry", None, Point3::new(0.0, 0.0, 0.0), 2.0),
            add_circle_loop(
                "bore-shoulder",
                Some("bore-shoulder"),
                Point3::new(0.0, 0.0, 10.0),
                2.0,
            ),
        ];
        add_face("bore-face", bore_surface, Sense::Reversed, bore_loops);

        let counterbore_surface = mint::<SurfaceId>("test:model:entity#counterbore-surface");
        geometry.surfaces.push(Surface {
            id: counterbore_surface.clone(),
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
                cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
                    Point3::new(0.0, 0.0, 10.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                    4.0,
                )
                .unwrap(),
            )),
            source_object: None,
        });
        let counterbore_loops = vec![
            add_circle_loop(
                "counterbore-shoulder",
                Some("counterbore-shoulder"),
                Point3::new(0.0, 0.0, 10.0),
                4.0,
            ),
            add_circle_loop("counterbore-entry", None, Point3::new(0.0, 0.0, 12.0), 4.0),
        ];
        add_face(
            "counterbore-face",
            counterbore_surface,
            Sense::Reversed,
            counterbore_loops,
        );

        let shoulder_surface = mint::<SurfaceId>("test:model:entity#shoulder-surface");
        geometry.surfaces.push(Surface {
            id: shoulder_surface.clone(),
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                    Point3::new(0.0, 0.0, 10.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                )
                .unwrap(),
            )),
            source_object: None,
        });
        let shoulder_loops = vec![
            add_circle_loop(
                "shoulder-inner",
                Some("bore-shoulder"),
                Point3::new(0.0, 0.0, 10.0),
                2.0,
            ),
            add_circle_loop(
                "shoulder-outer",
                Some("counterbore-shoulder"),
                Point3::new(0.0, 0.0, 10.0),
                4.0,
            ),
        ];
        add_face(
            "shoulder-face",
            shoulder_surface,
            Sense::Forward,
            shoulder_loops,
        );

        let body = mint::<BodyId>("test:model:entity#body");
        geometry.bodies.push(Body {
            id: body.clone(),
            kind: BodyKind::Solid,
            transform: None,
            name: None,
            color: None,
            visible: None,
            unstated: None,
        });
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
        let operations = vec![operation.clone()];
        let outputs = BTreeMap::from([(operation.clone(), vec![body.clone()])]);
        let body_faces = SolidBodyIndex::new(&ir)
            .connected_solid_body_faces(&body)
            .expect("solid body faces");
        assert_eq!(body_faces.len(), 3);
        let carriers = CarrierIndex::new(&ir);
        let cylinders = cylindrical_face_witnesses(&ir, &carriers, &body_faces).unwrap();
        assert_eq!(cylinders.len(), 2);
        assert!(plane_annulus_witness(
            &ir,
            &carriers,
            &body_faces,
            &cylinders[0],
            1,
            &cylinders[1],
            0,
        ));
        assert!(
            counterbore_cylinders(default_ctx, &ir, &carriers, &body_faces)
                .unwrap()
                .is_some()
        );
        let projection = counterbore_body_projection(
            default_ctx,
            &HoleGeometry::new(&ir),
            &operations,
            &outputs,
        )
        .unwrap()
        .expect("coaxial counterbore witness");
        assert_eq!(projection.outputs, outputs);
        assert_eq!(
            projection.diameters,
            BTreeMap::from([(operation.clone(), Length::new(4.0).unwrap())])
        );
        assert_eq!(
            projection.counterbores,
            BTreeMap::from([(
                operation.clone(),
                Counterbore {
                    diameter: cadmpeg_ir::scalar::PositiveLength::new(8.0).unwrap(),
                    depth: cadmpeg_ir::scalar::PositiveLength::new(2.0).unwrap(),
                },
            )])
        );
        let inferred = counterbore_body_projection(
            default_ctx,
            &HoleGeometry::new(&ir),
            &operations,
            &BTreeMap::new(),
        )
        .unwrap()
        .expect("unique connected solid counterbore witness");
        assert_eq!(inferred.outputs, outputs);
        assert_eq!(inferred.counterbores, projection.counterbores);
        assert_eq!(
            projection.placements,
            BTreeMap::from([(
                operation.clone(),
                HolePosition::Axis {
                    origin: cadmpeg_ir::units::FinitePoint3::new(Point3::new(0.0, 0.0, 0.0))
                        .unwrap(),
                    axis: cadmpeg_ir::units::NonzeroVector3::new(Vector3::new(0.0, 0.0, 1.0))
                        .unwrap(),
                },
            )])
        );
        let positions = vec![HolePosition::Axis {
            origin: cadmpeg_ir::units::FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).unwrap(),
            axis: cadmpeg_ir::units::NonzeroVector3::new(Vector3::new(0.0, 0.0, 1.0)).unwrap(),
        }];
        let definition = label_definition(
            "CBORE_HOLE",
            LabelSources {
                payload_strings: &["Hole_GeneralHole_Counterbored_Through"],
                hole: HoleProjection {
                    positions: positions.clone(),
                    diameter: Some(Length::new(4.0).unwrap()),
                    counterbore: projection.counterbores.get(&operation).copied(),
                    ..HoleProjection::default()
                },
                ..LabelSources::default()
            },
        );
        let length = |value| cadmpeg_ir::scalar::PositiveLength::new(value).unwrap();
        assert_eq!(
            definition,
            Definition::Hole(Hole {
                head: HoleHead::Counterbore(Some(Counterbore {
                    diameter: length(8.0),
                    depth: length(2.0),
                })),
                near_chamfer: None,
                far_chamfer: None,
                diameter: Some(length(4.0)),
                extent: Some(HoleExtent::Through),
                positions,
                resolved: None,
            })
        );

        let mut missing_shoulder = ir.clone();
        let removed = mint::<FaceId>("test:model:entity#shoulder-face");
        missing_shoulder
            .geometry
            .faces
            .retain(|face| face.id != removed);
        assert!(counterbore_body_projection(
            default_ctx,
            &HoleGeometry::new(&missing_shoulder),
            &operations,
            &outputs
        )
        .unwrap()
        .is_none());
        let mut sheet = ir.clone();
        sheet.geometry.bodies[0].kind = BodyKind::Sheet;
        assert!(counterbore_body_projection(
            default_ctx,
            &HoleGeometry::new(&sheet),
            &operations,
            &outputs
        )
        .unwrap()
        .is_none());
        assert!(counterbore_body_projection(
            default_ctx,
            &HoleGeometry::new(&ir),
            &[operation.clone(), "second-operation".into()],
            &BTreeMap::from([
                (operation, vec![body.clone()]),
                ("second-operation".into(), vec![body]),
            ]),
        )
        .unwrap()
        .is_none());
    });
}

#[test]
fn nx_offset_feature_requires_one_output_image_and_one_exact_distance() {
    ({
        let project_offset = |ir: &cadmpeg_ir::document::CadIr, outputs: &[BodyId]| {
            offset_surface_definition(
                &FeatureProjectionIndex::new(ProjectionArenas::of(ir)),
                outputs,
            )
        };

        let mut ir = cadmpeg_ir::document::CadIr::empty();
        let output = mint::<BodyId>("nx:s4:body#3");
        let make_offset = |ordinal: u32, distance: f64| {
            let owner =
                SurfaceId::mint(format!("nx:s4:offset-surf#{ordinal}")).expect("identity grammar");
            let procedural = ProceduralSurface::new(
                ProceduralSurfaceId::mint(format!("nx:s4:offset-construction#{ordinal}"))
                    .expect("identity grammar"),
                ProceduralSurfaceDefinition::Offset(
                    cadmpeg_ir::geometry::surface_payloads::OffsetSurfaceConstruction::try_new(
                        SurfaceId::mint(format!("nx:s4:nurbs-surf#{ordinal}"))
                            .expect("identity grammar"),
                        distance,
                        cadmpeg_ir::geometry::OffsetAsm::Legacy {
                            u_sense: 1,
                            v_sense: 1,
                            flags: cadmpeg_ir::geometry::LegacyExtensionFlags::Absent {},
                            cache: None,
                        },
                    )
                    .unwrap(),
                ),
                None,
            );
            (owner, procedural)
        };
        for ordinal in 0..2 {
            let (owner, procedural) = make_offset(ordinal, 30.0);
            attach_test_body_procedural_surface(&mut ir, &output, owner, procedural);
        }

        let (definition, supports) =
            project_offset(&ir, std::slice::from_ref(&output)).expect("unique offset distance");
        assert_eq!(supports.len(), 2);
        assert!(matches!(
            definition,
            Definition::Offset {
                faces: FaceOperand::Native(_),
                distance: None,
            }
        ));

        let input = mint::<BodyId>("nx:s4:body#input");
        for ordinal in 0..2 {
            attach_test_body_surface(
                &mut ir,
                &input,
                SurfaceId::mint(format!("nx:s4:nurbs-surf#{ordinal}")).expect("identity grammar"),
            );
        }
        let (definition, _) =
            project_offset(&ir, std::slice::from_ref(&output)).expect("uniquely faced supports");
        assert!(matches!(
            definition,
            Definition::Offset {
                faces: FaceOperand::Resolved { faces, .. },
                distance: Some(actual_distance),
            } if (faces.len() == 2) && actual_distance.get() == 30.0
        ));

        for face in ir.geometry.faces.iter_mut().filter(|face| {
            face.surface.as_str() == "nx:s4:nurbs-surf#0"
                || face.surface.as_str() == "nx:s4:nurbs-surf#1"
        }) {
            face.sense = cadmpeg_ir::topology::Sense::Reversed;
        }
        let (definition, _) = project_offset(&ir, std::slice::from_ref(&output))
            .expect("uniformly reversed support faces");
        assert!(matches!(
            definition,
            Definition::Offset {
                distance: Some(actual_distance),
                ..
            } if actual_distance.get() == -30.0
        ));

        ir.geometry
            .faces
            .iter_mut()
            .find(|face| face.surface == mint::<SurfaceId>("nx:s4:nurbs-surf#0"))
            .expect("first support face")
            .sense = cadmpeg_ir::topology::Sense::Forward;
        let (definition, _) = project_offset(&ir, std::slice::from_ref(&output))
            .expect("mixed support-face orientations retain offset family");
        assert!(matches!(
            definition,
            Definition::Offset {
                faces: FaceOperand::Resolved { .. },
                distance: None,
            }
        ));

        let mut ambiguous = ir.clone();
        attach_test_body_surface(
            &mut ambiguous,
            &mint::<BodyId>("nx:s4:body#duplicate"),
            mint::<SurfaceId>("nx:s4:nurbs-surf#0"),
        );
        let (definition, _) = project_offset(&ambiguous, std::slice::from_ref(&output))
            .expect("offset semantics survive ambiguous face identity");
        assert!(matches!(
            definition,
            Definition::Offset {
                faces: FaceOperand::Native(_),
                distance: None,
            }
        ));

        let (unowned, procedural) = make_offset(99, -40.0);
        insert_test_procedural_surface(&mut ir, &unowned, procedural);
        assert!(project_offset(&ir, std::slice::from_ref(&output)).is_some());
        ir.geometry.procedural_surfaces.pop();
        ir.geometry.surfaces.pop();

        let (owner, conflicting) = make_offset(2, -30.0);
        attach_test_body_procedural_surface(&mut ir, &output, owner, conflicting);
        assert!(project_offset(&ir, &[output]).is_none());
    });
}

#[test]
fn nx_thicken_feature_uses_the_magnitude_of_one_owned_offset_distance() {
    ({
        let project_thicken = |ir: &cadmpeg_ir::document::CadIr, outputs: &[BodyId]| {
            thicken_definition(
                &FeatureProjectionIndex::new(ProjectionArenas::of(ir)),
                outputs,
            )
        };

        let mut ir = cadmpeg_ir::document::CadIr::empty();
        let output = mint::<BodyId>("nx:s4:body#3");
        let make_offset = |ordinal: u32, distance: f64| {
            let owner =
                SurfaceId::mint(format!("nx:s4:offset-surf#{ordinal}")).expect("identity grammar");
            let procedural = ProceduralSurface::new(
                ProceduralSurfaceId::mint(format!("nx:s4:offset-construction#{ordinal}"))
                    .expect("identity grammar"),
                ProceduralSurfaceDefinition::Offset(
                    cadmpeg_ir::geometry::surface_payloads::OffsetSurfaceConstruction::try_new(
                        SurfaceId::mint(format!("nx:s4:nurbs-surf#{ordinal}"))
                            .expect("identity grammar"),
                        distance,
                        cadmpeg_ir::geometry::OffsetAsm::Legacy {
                            u_sense: 1,
                            v_sense: 1,
                            flags: cadmpeg_ir::geometry::LegacyExtensionFlags::Absent {},
                            cache: None,
                        },
                    )
                    .unwrap(),
                ),
                None,
            );
            (owner, procedural)
        };
        for ordinal in 0..2 {
            let (owner, procedural) = make_offset(ordinal, -12.5);
            attach_test_body_procedural_surface(&mut ir, &output, owner, procedural);
        }

        let (definition, supports) = project_thicken(&ir, std::slice::from_ref(&output))
            .expect("unique nonzero offset distance");
        assert_eq!(supports.len(), 2);
        assert!(matches!(
            definition,
            Definition::Thicken {
                faces: FaceOperand::Native(_),
                thickness: Some(actual_thickness),
                side: None, .. } if actual_thickness.get() == 12.5
        ));

        let mut sheet_output = ir.clone();
        sheet_output
            .geometry
            .bodies
            .iter_mut()
            .find(|body| body.id == output)
            .expect("output body")
            .kind = cadmpeg_ir::topology::BodyKind::Sheet;
        assert!(project_thicken(&sheet_output, std::slice::from_ref(&output)).is_none());

        let input = mint::<BodyId>("nx:s4:body#input");
        for ordinal in 0..2 {
            attach_test_body_surface(
                &mut ir,
                &input,
                SurfaceId::mint(format!("nx:s4:nurbs-surf#{ordinal}")).expect("identity grammar"),
            );
        }
        let (definition, _) =
            project_thicken(&ir, std::slice::from_ref(&output)).expect("uniquely faced supports");
        assert!(matches!(
            definition,
            Definition::Thicken {
                faces: FaceOperand::Resolved { faces, .. },
                side: Some(ThickenSide::Inside),
                ..
            } if faces.len() == 2
        ));

        ir.geometry
            .faces
            .iter_mut()
            .find(|face| face.surface == mint::<SurfaceId>("nx:s4:nurbs-surf#1"))
            .expect("second support face")
            .sense = cadmpeg_ir::topology::Sense::Reversed;
        let (definition, _) = project_thicken(&ir, std::slice::from_ref(&output))
            .expect("mixed support senses preserve thicken semantics");
        assert!(matches!(
            definition,
            Definition::Thicken {
                faces: FaceOperand::Resolved { .. },
                side: None,
                ..
            }
        ));

        let (unowned, procedural) = make_offset(99, 40.0);
        insert_test_procedural_surface(&mut ir, &unowned, procedural);
        assert!(project_thicken(&ir, std::slice::from_ref(&output)).is_some());
        ir.geometry.procedural_surfaces.pop();
        ir.geometry.surfaces.pop();

        let (owner, conflicting) = make_offset(2, 12.5);
        attach_test_body_procedural_surface(&mut ir, &output, owner, conflicting);
        assert!(project_thicken(&ir, &[output]).is_none());

        let zero_output = mint::<BodyId>("nx:s4:body#4");
        let (owner, zero) = make_offset(3, 0.0);
        attach_test_body_procedural_surface(&mut ir, &zero_output, owner, zero);
        assert!(project_thicken(&ir, &[zero_output]).is_none());
    });
}

#[test]
fn nx_thicken_symmetric_offsets_require_identical_support_sets() {
    use cadmpeg_ir::geometry::ProceduralSurface;
    use cadmpeg_ir::ids::{BodyId, ProceduralSurfaceId, SurfaceId};

    ({
        let project_thicken = |ir: &cadmpeg_ir::document::CadIr, outputs: &[BodyId]| {
            thicken_definition(
                &FeatureProjectionIndex::new(ProjectionArenas::of(ir)),
                outputs,
            )
        };

        let mut ir = cadmpeg_ir::document::CadIr::empty();
        let output = mint::<BodyId>("nx:s4:body#symmetric");
        let input = mint::<BodyId>("nx:s4:body#input");
        let support = mint::<SurfaceId>("nx:s4:nurbs-surf#0");
        attach_test_body_surface(&mut ir, &input, support.clone());
        let make_offset = |ordinal: u32, support: SurfaceId, distance: f64| {
            let owner =
                SurfaceId::mint(format!("nx:s4:offset-surf#{ordinal}")).expect("identity grammar");
            let procedural = ProceduralSurface::new(
                ProceduralSurfaceId::mint(format!("nx:s4:offset-construction#{ordinal}"))
                    .expect("identity grammar"),
                ProceduralSurfaceDefinition::Offset(
                    cadmpeg_ir::geometry::surface_payloads::OffsetSurfaceConstruction::try_new(
                        support,
                        distance,
                        cadmpeg_ir::geometry::OffsetAsm::Legacy {
                            u_sense: 1,
                            v_sense: 1,
                            flags: cadmpeg_ir::geometry::LegacyExtensionFlags::Absent {},
                            cache: None,
                        },
                    )
                    .unwrap(),
                ),
                None,
            );
            (owner, procedural)
        };
        for (ordinal, distance) in [(0, -6.25), (1, 6.25)] {
            let (owner, procedural) = make_offset(ordinal, support.clone(), distance);
            attach_test_body_procedural_surface(&mut ir, &output, owner, procedural);
        }

        let (definition, supports) =
            project_thicken(&ir, std::slice::from_ref(&output)).expect("matched symmetric offsets");
        assert_eq!(supports, std::slice::from_ref(&support));
        assert!(matches!(
            definition,
            Definition::Thicken {
                faces: FaceOperand::Resolved { faces, .. },
                thickness: Some(actual_thickness),
                side: Some(ThickenSide::Both), .. } if (faces.len() == 1) && actual_thickness.get() == 12.5
        ));

        let mut mismatched_support = ir.clone();
        mismatched_support
            .geometry
            .procedural_surfaces
            .last_mut()
            .expect("positive offset")
            .edit_definition(|definition| {
                let ProceduralSurfaceDefinition::Offset(definition_payload) = definition else {
                    panic!("unexpected branch")
                };
                definition_payload.set_support(mint::<SurfaceId>("nx:s4:nurbs-surf#other"));
            });
        assert!(project_thicken(&mismatched_support, std::slice::from_ref(&output)).is_none());

        ir.geometry
            .procedural_surfaces
            .last_mut()
            .expect("positive offset")
            .edit_definition(|definition| {
                let ProceduralSurfaceDefinition::Offset(definition_payload) = definition else {
                    panic!("unexpected branch")
                };
                {
                    let replacement = 7.0;
                    edit::replace(definition_payload, |previous| {
                        cadmpeg_ir::geometry::surface_payloads::OffsetSurfaceConstruction::try_new(
                            previous.support().clone(),
                            replacement,
                            previous.asm().expect("stated ASM form").to_raw(),
                        )
                    })
                }
                .unwrap();
            });
        assert!(project_thicken(&ir, std::slice::from_ref(&output)).is_none());
    });
}

#[test]
fn solid_body_index_uses_last_record_wins_for_duplicate_topology_ids() {
    use cadmpeg_ir::ids::{FaceId, RegionId, ShellId};
    use cadmpeg_ir::topology::{Body, BodyKind, Face, FaceLoops, Region, Sense, Shell};

    let body = mint::<BodyId>("test:model:entity#body");
    let other_body = mint::<BodyId>("test:model:entity#other-body");
    let region = mint::<RegionId>("test:model:entity#region");
    let other_region = mint::<RegionId>("test:model:entity#other-region");
    let shell = mint::<ShellId>("test:model:entity#shell");
    let face = mint::<FaceId>("test:model:entity#face");
    let old_surface = mint::<SurfaceId>("test:model:entity#surface-old");
    let new_surface = mint::<SurfaceId>("test:model:entity#surface-new");

    let mut ir = cadmpeg_ir::document::CadIr::empty();
    ir.geometry.bodies.push(Body {
        id: body.clone(),
        kind: BodyKind::Sheet,
        transform: None,
        name: None,
        color: None,
        visible: None,
        unstated: None,
    });
    ir.geometry.bodies.push(Body {
        id: body.clone(),
        kind: BodyKind::Solid,
        transform: None,
        name: None,
        color: None,
        visible: None,
        unstated: None,
    });
    ir.geometry
        .regions
        .push(Region::new(region.clone(), other_body, vec![shell.clone()]));
    ir.geometry.regions.push(Region::new(
        region.clone(),
        body.clone(),
        vec![shell.clone()],
    ));
    ir.geometry
        .shells
        .push(Shell::new(shell.clone(), other_region));
    ir.geometry
        .shells
        .push(Shell::new(shell.clone(), region.clone()));
    ir.geometry.faces.push(Face {
        id: face.clone(),
        shell: shell.clone(),
        surface: old_surface,
        sense: Sense::Forward,
        loops: FaceLoops::unspecified(Vec::new()),
        name: None,
        color: None,
        tolerance: None,
    });
    ir.geometry.faces.push(Face {
        id: face.clone(),
        shell: shell.clone(),
        surface: new_surface.clone(),
        sense: Sense::Forward,
        loops: FaceLoops::unspecified(Vec::new()),
        name: None,
        color: None,
        tolerance: None,
    });

    let faces = SolidBodyIndex::new(&ir)
        .connected_solid_body_faces(&body)
        .expect("last Solid body record should win over earlier Sheet duplicate");
    assert_eq!(faces.len(), 1);
    assert_eq!(faces[0].id, face);
    assert_eq!(faces[0].surface, new_surface);
}
