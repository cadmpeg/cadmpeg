// SPDX-License-Identifier: Apache-2.0

use super::*;

fn resolved(
    scope_def: &cadmpeg_ir::ids::ProductDefinitionId,
    stored_start: bool,
    records: &crate::design_v11::Records,
) -> (
    cadmpeg_ir::CadIr,
    Vec<cadmpeg_ir::report::loss::LossNote>,
    Vec<crate::design_v11::exactness::Mark>,
) {
    use std::collections::BTreeMap;

    use cadmpeg_ir::brep::Topology;
    use cadmpeg_ir::design::container::{Container, OrderedKind, Rollback};
    use cadmpeg_ir::design::evaluation::{Evaluation, StateBase, StateContent, StateDelta};
    use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation};
    use cadmpeg_ir::design::ops::sketch::SolveState;
    use cadmpeg_ir::design::refs::{Evaluated, Member, Position};
    use cadmpeg_ir::design::scope::DesignScope;
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, Surface, SurfaceGeometry};
    use cadmpeg_ir::ids::{BodyId, FaceId, RegionId, ShellId, SurfaceId};
    use cadmpeg_ir::math::Vector3;
    use cadmpeg_ir::scalar::{FinitePoint3, UnitVector3};
    use cadmpeg_ir::topology::{Body, BodyKind, Face, FaceLoops, Region, Sense, Shell};

    let doc_builder = length(
        document(to(DesignExtrudeExtent::SymmetricDistance)),
        "AlongDistance",
        10.0,
    );
    let stated_doc = doc_builder.stated();
    let code = F3dLossCode::FeatureExtrudeSymmetricMeasureUnstated.kind();
    assert!(stated_doc.losses.iter().any(|loss| loss.code == code));

    let mut ir = cadmpeg_ir::CadIr::empty();
    let feat_id = doc_builder.id();
    let container_id = cadmpeg_ir::design::ids::ContainerId::mint("f3d:design:timeline#1").unwrap();
    let sk_id = SketchId::mint("f3d:model:sketch#1").unwrap();
    ir.design.features.push(Feature::new(
        feat_id.clone(),
        FeatureDefinition::new(stated_doc.operation.clone()),
    ));
    ir.design.scopes.push(DesignScope {
        definition: scope_def.clone(),
        roots: vec![container_id.clone()],
        active_configuration: None,
        active_arrangements: BTreeSet::new(),
        occurrences: BTreeMap::new(),
        current: Vec::new(),
        unproduced: BTreeSet::new(),
        unstated: None,
    });
    ir.design.containers.push(Container::Ordered {
        id: container_id.clone(),
        name: None,
        kind: OrderedKind::Timeline,
        members: vec![Member::Feature(feat_id.clone())],
        folders: Vec::new(),
        rollback: Some(Rollback::End),
        placement: None,
    });
    let frame = cadmpeg_ir::design::construction::FrameValue {
        origin: FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).unwrap(),
        x_axis: UnitVector3::X_AXIS,
        y_axis: UnitVector3::Y_AXIS,
        z_axis: UnitVector3::Z_AXIS,
    };
    ir.design.sketches.push(Sketch::new(
        sk_id.clone(),
        feat_id.clone(),
        SketchPlane::Placed(Box::new(cadmpeg_ir::design::construction::Construction {
            inputs: Vec::new(),
            after: Vec::new(),
            solution: None,
            mode: None,
            resolved: Some(frame),
            resolved_in: BTreeMap::new(),
        })),
        SketchSolve {
            state: Some(SolveState::Full),
            ..SketchSolve::new(EvaluationStatus::Current)
        },
    ));
    let literal_ten = Dimension::Literal(cadmpeg_ir::scalar::Length::new(10.0).unwrap());
    if let FeatureOperation::Extrude(ext) = &mut ir.design.features[0].definition.operation {
        ext.span = Some(Span::Symmetric {
            amount: Some(literal_ten),
            measure: None,
            limit: None,
        });
        ext.profile.picks = Picks::Named(
            cadmpeg_ir::design::selection::Members::try_from(vec![
                cadmpeg_ir::design::selection::Picked::new(PickTarget::Sketch(sk_id)),
            ])
            .unwrap(),
        );
    }

    let mut topo_after = Topology::default();
    let b_id = BodyId::mint("f3d:brep:body#1").unwrap();
    let r_id = RegionId::mint("f3d:brep:region#1").unwrap();
    let s_id = ShellId::mint("f3d:brep:shell#1").unwrap();
    topo_after
        .bodies
        .push(Body::new(b_id.clone(), BodyKind::Solid));
    topo_after
        .regions
        .push(Region::new(r_id.clone(), b_id, vec![s_id.clone()]));
    topo_after.shells.push(Shell::new(s_id.clone(), r_id));
    for (idx, z) in [(1, -10.0), (2, 10.0)] {
        let surf_id = SurfaceId::mint(format!("f3d:brep:surface#{idx}")).unwrap();
        let fc_id = FaceId::mint(format!("f3d:brep:face#{idx}")).unwrap();
        topo_after.surfaces.push(Surface::new(
            surf_id.clone(),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                PlaneSurface::try_new(
                    Point3::new(0.0, 0.0, z),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                )
                .unwrap(),
            )),
        ));
        topo_after.faces.push(Face::new(
            fc_id,
            s_id.clone(),
            surf_id,
            Sense::Forward,
            FaceLoops::unspecified(Vec::new()),
        ));
    }
    ir.design.evaluations = vec![
        Evaluation {
            content: Some(StateContent {
                base: StateBase::Empty,
                delta: StateDelta::default(),
            }),
            ..Evaluation::new(
                cadmpeg_ir::design::ids::EvaluationId::mint("f3d:design:evaluation#start").unwrap(),
                scope_def.clone(),
                Evaluated::State(Position::Start(container_id)),
                EvaluationStatus::Current,
            )
        },
        Evaluation {
            content: Some(StateContent {
                base: StateBase::Empty,
                delta: StateDelta {
                    records: topo_after,
                    ..StateDelta::default()
                },
            }),
            ..Evaluation::new(
                cadmpeg_ir::design::ids::EvaluationId::mint("f3d:design:evaluation#after").unwrap(),
                scope_def.clone(),
                Evaluated::State(Position::After(Member::Feature(feat_id.clone()))),
                EvaluationStatus::Current,
            )
        },
    ];

    if !stored_start {
        ir.design.evaluations.remove(0);
    }
    let mut marks = Vec::new();
    let mut losses = stated_doc.losses.clone();
    super::resolve_symmetric_measures(
        &mut ir,
        records,
        Some(&crate::tree::file_root_id()),
        &cadmpeg_core::decode::ResourceLimits::default(),
        &mut marks,
        &mut losses,
    );
    (ir, losses, marks)
}

fn span_of(ir: &cadmpeg_ir::CadIr) -> Option<Span<cadmpeg_ir::scalar::Length>> {
    let cadmpeg_ir::design::feature::FeatureOperation::Extrude(extrude) =
        &ir.design.features[0].definition.operation
    else {
        panic!("extrude");
    };
    extrude.span.clone()
}

fn measured(measure: Option<SymmetricMeasure>) -> Span<cadmpeg_ir::scalar::Length> {
    Span::Symmetric {
        amount: Some(Dimension::Literal(
            cadmpeg_ir::scalar::Length::new(10.0).unwrap(),
        )),
        measure,
        limit: None,
    }
}

#[test]
fn resolve_symmetric_measures_upgrades_from_states_and_keeps_unproven_unstated() {
    let records = crate::design_v11::Records::default();
    let (ir, losses, marks) = resolved(&crate::tree::file_root_id(), true, &records);
    assert_eq!(
        span_of(&ir),
        Some(measured(Some(SymmetricMeasure::PerSide)))
    );
    let code = F3dLossCode::FeatureExtrudeSymmetricMeasureUnstated.kind();
    assert!(losses.iter().all(|loss| loss.code != code));
    assert_eq!(marks.len(), 1);
    assert_eq!(marks[0].field, "value.span.measure");
    assert_eq!(marks[0].exactness, Exactness::Derived);
}

/// The root component of an archive member is not the one of the archive.
#[test]
fn a_member_document_gives_its_root_component_the_empty_start() {
    let mut records = document(to(DesignExtrudeExtent::SymmetricDistance)).records;
    records.design_parameter_scopes[0].input_states =
        vec![crate::design_v11::body::tests::state(4, Vec::new())];
    let member = cadmpeg_f3d_native::ids::member_definition_id(None, "1").unwrap();
    let (ir, ..) = resolved(&member, false, &records);
    assert_eq!(
        span_of(&ir),
        Some(measured(Some(SymmetricMeasure::PerSide)))
    );
    let component =
        cadmpeg_ir::ids::ProductDefinitionId::mint("f3d:model:product-definition#2").unwrap();
    let (ir, ..) = resolved(&component, false, &records);
    assert_eq!(span_of(&ir), Some(measured(None)));
}

#[test]
fn the_legacy_shifted_measurement_word_sets_the_measure_and_charges_an_opaque_word() {
    use cadmpeg_f3d_native::records::feature::extrude::{
        DesignExtrudeDistanceTail, DesignExtrudeMeasurement,
    };

    for (measurement, target_option, expected) in [
        (
            DesignExtrudeMeasurement::EachSide,
            0,
            SymmetricMeasure::PerSide,
        ),
        (
            DesignExtrudeMeasurement::WholeTravel,
            0,
            SymmetricMeasure::Total,
        ),
        (
            DesignExtrudeMeasurement::EachSide,
            0x3b68_9d7b,
            SymmetricMeasure::PerSide,
        ),
    ] {
        let mut record = stored(to(DesignExtrudeExtent::SymmetricDistance));
        record.extrude_prologue = Some(DesignExtrudePrologue::LegacyShifted {
            operation_prefix_marker_offset: None,
            common: cadmpeg_f3d_native::records::feature::extrude::ExtrudeShiftedCommon {
                operation: DesignExtrudeOperation::NewBody,
                operation_offset: 27,
                direction_face_extend_values: [3, 2],
                side_extent_discriminators: [1, 0],
                side_extent_discriminator_offsets: [116, 130],
                direction_face_extend_offsets: [31, 35],
                direction_reversed: false,
                direction_reversed_offset: 39,
                solid_operation: true,
                solid_operation_offset: 40,
                start: DesignExtrudeStart::ProfilePlane,
                start_offset: 41,
            },
            extent: Some(DesignExtrudeExtent::SymmetricDistance),
            distance_tail: Some(DesignExtrudeDistanceTail {
                target_option,
                target_option_offset: 125,
                measurement,
                measurement_offset: 151,
            }),
        });
        let stated = length(with(extrusion(record)), "AlongDistance", 8.0).stated();
        assert_eq!(
            extrude(&stated).span,
            Some(Span::Symmetric {
                amount: Some(parameter(0)),
                measure: Some(expected),
                limit: None,
            })
        );
        assert!(reading_of(&stated).is_none());
        assert!(
            !charged(
                &stated,
                F3dLossCode::FeatureExtrudeOpaqueDistanceWordAssumed
            ),
            "{target_option}"
        );
    }
}
