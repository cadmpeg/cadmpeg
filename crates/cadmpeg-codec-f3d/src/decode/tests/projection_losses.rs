// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::codec::DecodeBody;
use cadmpeg_ir::design::ids::{
    ParameterId, SketchConstraintId, SketchEntityId, SketchId, SpatialSketchEntityId,
    SpatialSketchId,
};
use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::report::Severity;

use crate::design::sketches::{
    Sketch, SketchConstraint, SketchConstraintDefinition, SketchEntity, SketchGeometry, Sketches,
    SpatialSketchConstraint, SpatialSketchConstraintDefinition,
};
use crate::loss::F3dLossCode;
use crate::test_support::sketch_relations::memberless_relation;
use cadmpeg_f3d_native::native::F3dNative;
use cadmpeg_f3d_native::records::parameters::{DesignCompanionPayload, DesignParameterCompanion};
use cadmpeg_f3d_native::records::sketch_geometry::{
    SketchCurveIdentity, SketchPoint, SketchPointClosure, SketchPointCompanion, SketchPointDraft,
    SketchPointRecordForm, SketchSurface, SketchSurfaceGeometry,
};

const STREAM: &str = "f3d:Design/BulkStream.dat";

fn report() -> DecodeBody {
    DecodeBody::new(cadmpeg_ir::report::decode::DecodeTransfer::at(
        cadmpeg_core::decode::DecodeDepth::Design,
        true,
    ))
}

fn projection_losses(native: &F3dNative, sketches: &Sketches) -> Vec<LossNote> {
    let mut report = report();
    super::super::report_design_projection_gaps(&mut report, native, sketches).unwrap();
    report.losses
}

#[track_caller]
fn assert_names_one(losses: &[LossNote], code: F3dLossCode, id: &str) {
    assert_eq!(names_one(losses, code, id).severity, Severity::Warning);
}

#[track_caller]
fn names_one<'a>(losses: &'a [LossNote], code: F3dLossCode, id: &str) -> &'a LossNote {
    let charged = losses
        .iter()
        .filter(|loss| loss.code == code.kind())
        .collect::<Vec<_>>();
    let &[loss] = charged.as_slice() else {
        panic!("one {code:?}: {losses:?}");
    };
    assert!(loss.message.contains(id), "{}", loss.message);
    loss
}

fn point(record_index: u32) -> SketchPoint {
    SketchPoint::try_from(SketchPointDraft {
        id: format!("{STREAM}:sketch-point#{record_index}"),
        record_index,
        owner_reference: Some(1),
        geometry_group: None,
        class_tag: "256".to_owned().try_into().unwrap(),
        byte_offset: 0,
        coordinate_offset: 0,
        companion: SketchPointCompanion {
            incident_curves: Vec::new(),
        },
        record_form: SketchPointRecordForm::version11(
            std::num::NonZeroU64::new(u64::from(record_index)).unwrap(),
            SketchPointClosure::Selector0State0,
            None,
            0.0,
        ),
        paired_reference: 0,
        coordinates: Point2::new(0.0, 0.0),
    })
    .unwrap()
}

fn curve(record_index: u32) -> SketchCurveIdentity {
    SketchCurveIdentity {
        id: format!("{STREAM}:sketch-curve-identity#{record_index}"),
        record_index,
        owner_reference: Some(1),
        geometry_group: None,
        class_tag: "375".to_owned().try_into().unwrap(),
        byte_offset: 0,
        geometry_offset: 0,
        entity_genesis: None,
        primary_id: std::num::NonZeroU64::new(u64::from(record_index)).unwrap(),
        secondary_id: 0,
        geometry: None,
        planar_z_noise: None,
        tail_marker: None,
        construction: None,
        fixed: None,
    }
}

fn surface(record_index: u32, owner_reference: Option<u32>) -> SketchSurface {
    SketchSurface {
        id: format!("{STREAM}:sketch-surface#{record_index}"),
        record_index,
        owner_reference,
        class_tag: "376".to_owned().try_into().unwrap(),
        byte_offset: 0,
        entity_genesis: None,
        persistent_id: std::num::NonZeroU64::new(u64::from(record_index)).unwrap(),
        geometry: SketchSurfaceGeometry::from_parts(
            1,
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![0.0, 0.0, 1.0, 1.0],
            vec![
                vec![Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 1.0, 0.0)],
                vec![Point3::new(1.0, 0.0, 0.0), Point3::new(1.0, 1.0, 0.0)],
            ],
        )
        .unwrap(),
    }
}

fn sketch_id() -> SketchId {
    SketchId::mint("synthetic:test:id#sketch").unwrap()
}

fn entity_of(native_ref: &str) -> SketchEntity {
    SketchEntity::new(
        SketchEntityId::mint("synthetic:test:id#entity").unwrap(),
        sketch_id(),
        SketchGeometry::point(Point2::new(0.0, 0.0)).unwrap(),
    )
    .with_native_ref(Some(native_ref.to_owned()))
}

fn native_constraint(native_ref: Option<&str>) -> SketchConstraint {
    SketchConstraint {
        id: SketchConstraintId::mint("synthetic:test:id#constraint").unwrap(),
        sketch: sketch_id(),
        definition: SketchConstraintDefinition::Native {
            native_kind: cadmpeg_core::text::NonBlankString::new("parallel").unwrap(),
            native_state: None,
            native_properties: std::collections::BTreeMap::new(),
            entities: Vec::new(),
            parameter: None,
            operands: Vec::new(),
        },
        driving: None,
        native_ref: native_ref.map(str::to_owned),
    }
}

#[test]
fn a_placement_without_a_sketch_is_charged_by_name() {
    let (stated, sketch) = crate::design::test_support::placed_sketch(20, 10, 1);
    let (lost, _) = crate::design::test_support::placed_sketch(21, 11, 2);
    let sketches = Sketches {
        planar: vec![Sketch {
            native_ref: Some(stated.id.clone()),
            ..sketch
        }],
        ..Sketches::default()
    };
    let lost_id = lost.id.clone();
    let mut native = F3dNative::default();
    native.design_sketch_placements = vec![stated, lost];
    let losses = projection_losses(&native, &sketches);
    assert_names_one(&losses, F3dLossCode::SketchPlacementUnprojected, &lost_id);
    assert!(!losses[0]
        .message
        .contains(&native.design_sketch_placements[0].id));
    assert_eq!(losses.len(), 1, "{losses:?}");
}

#[test]
fn a_point_without_an_entity_is_charged_by_name() {
    let mut native = F3dNative::default();
    native.sketch_points = vec![point(30), point(31)];
    let sketches = Sketches {
        entities: vec![entity_of(&native.sketch_points[0].id)],
        ..Sketches::default()
    };
    let losses = projection_losses(&native, &sketches);
    assert_names_one(
        &losses,
        F3dLossCode::SketchPointUnprojected,
        &native.sketch_points[1].id,
    );
    assert!(!losses[0].message.contains(&native.sketch_points[0].id));
    assert_eq!(losses.len(), 1, "{losses:?}");
}

#[test]
fn a_curve_without_an_entity_is_charged_by_name() {
    let mut native = F3dNative::default();
    native.sketch_curve_identities = vec![curve(40), curve(41)];
    let sketches = Sketches {
        entities: vec![entity_of(&native.sketch_curve_identities[0].id)],
        ..Sketches::default()
    };
    let losses = projection_losses(&native, &sketches);
    assert_names_one(
        &losses,
        F3dLossCode::SketchCurveUnprojected,
        &native.sketch_curve_identities[1].id,
    );
    assert!(!losses[0]
        .message
        .contains(&native.sketch_curve_identities[0].id));
    assert_eq!(losses.len(), 1, "{losses:?}");
}

#[test]
fn a_surface_without_an_entity_is_charged_by_name_with_or_without_an_owner() {
    for owner in [None, Some(1)] {
        let mut native = F3dNative::default();
        native.sketch_surfaces = vec![surface(50, owner), surface(51, owner)];
        let sketches = Sketches {
            entities: vec![entity_of(&native.sketch_surfaces[0].id)],
            ..Sketches::default()
        };
        let losses = projection_losses(&native, &sketches);
        assert_names_one(
            &losses,
            F3dLossCode::SketchSurfaceUnprojected,
            &native.sketch_surfaces[1].id,
        );
        assert!(!losses[0].message.contains(&native.sketch_surfaces[0].id));
        assert_eq!(losses.len(), 1, "{losses:?}");
    }
}

#[test]
fn a_relation_is_charged_by_the_constraint_that_states_it() {
    let id = |record_index: u32| format!("{STREAM}:sketch-relation#{record_index}");
    let mut native = F3dNative::default();
    native.sketch_relations = [60, 61, 62]
        .map(|record_index| memberless_relation(&id(record_index), record_index, 0))
        .into();
    let mut sketches = Sketches {
        constraints: vec![native_constraint(Some(&id(60)))],
        ..Sketches::default()
    };
    sketches.constraints.push(SketchConstraint {
        id: SketchConstraintId::mint("synthetic:test:id#typed").unwrap(),
        definition: SketchConstraintDefinition::Fixed {
            entity: SketchEntityId::mint("synthetic:test:id#entity").unwrap(),
        },
        ..native_constraint(Some(&id(61)))
    });
    let losses = projection_losses(&native, &sketches);
    assert_names_one(&losses, F3dLossCode::SketchRelationNativeRetained, &id(60));
    assert_names_one(&losses, F3dLossCode::SketchRelationUnprojected, &id(62));
    assert_eq!(losses.len(), 2, "{losses:?}");
}

#[test]
fn a_native_dimension_is_charged_by_name() {
    let sketches = Sketches {
        constraints: vec![native_constraint(None)],
        spatial_constraints: vec![SpatialSketchConstraint {
            id: SketchConstraintId::mint("synthetic:test:id#spatial-constraint").unwrap(),
            sketch: SpatialSketchId::mint("synthetic:test:id#spatial").unwrap(),
            definition: SpatialSketchConstraintDefinition::Native {
                native_kind: cadmpeg_core::text::NonBlankString::new("parallel").unwrap(),
                native_state: None,
                parameter: None,
                operands: Vec::new(),
            },
            driving: None,
            native_ref: None,
        }],
        ..Sketches::default()
    };
    let losses = projection_losses(&F3dNative::default(), &sketches);
    let loss = names_one(
        &losses,
        F3dLossCode::SketchDimensionNativeRetained,
        sketches.constraints[0].id.as_str(),
    );
    assert_eq!(loss.severity, Severity::Warning);
    assert!(loss
        .message
        .contains(sketches.spatial_constraints[0].id.as_str()));
    assert_eq!(losses.len(), 1, "{losses:?}");
}

fn dimension() -> F3dNative {
    use crate::design::decode::parameters::parse_design_parameter_record;
    use crate::design::test_support::parameter_record;
    use cadmpeg_f3d_native::records::parameters::{DesignParameterOwner, DesignParameterOwnerWire};
    let mut parameter = parse_design_parameter_record(&parameter_record(
        Some(21),
        "2 mm",
        "Linear Dimension-4",
        Some("mm"),
        "d4",
        0.2,
    ))
    .unwrap();
    parameter.id = format!("{STREAM}:design-parameter#20");
    parameter.record_index = 20;
    let owner = DesignParameterOwner::try_from(DesignParameterOwnerWire {
        id: format!("{STREAM}:design-parameter-owner#21"),
        byte_offset: 0,
        frame_length: 104,
        class_tag: "292".to_owned().try_into().unwrap(),
        record_index: 21,
        scope_record_index: 10,
        local_ordinal: 0,
        evaluated_value: cadmpeg_ir::scalar::FiniteReal::new(0.2).unwrap(),
        evaluated_value_offset: 40,
        parameter_record_index: parameter.record_index,
        owned_ordinal: 0,
        variant: Some(0),
        companion_record_index: 22,
    })
    .unwrap();
    let companion = DesignParameterCompanion::unbound(
        format!("{STREAM}:design-parameter-companion#22"),
        0,
        "408".to_owned().try_into().unwrap(),
        22,
        21,
        std::num::NonZeroU64::new(1).unwrap(),
        0,
    )
    .bound(DesignCompanionPayload::new(58, 200, Vec::new()));
    let mut native = F3dNative::default();
    native.design_parameters.push(parameter);
    native.design_parameter_owners.push(owner);
    native.design_parameter_companions.push(companion);
    native
}

#[test]
fn a_dimension_without_a_constraint_is_charged_by_name() {
    let native = dimension();
    let parameter = &native.design_parameters[0];
    let losses = projection_losses(&native, &Sketches::default());
    assert_names_one(&losses, F3dLossCode::DimensionUnprojected, &parameter.id);
    assert_names_one(
        &losses,
        F3dLossCode::ParameterOwnerUnrecognized,
        &parameter.id,
    );
    assert_eq!(losses.len(), 2, "{losses:?}");

    let sketches = Sketches {
        spatial_constraints: vec![SpatialSketchConstraint {
            id: SketchConstraintId::mint("synthetic:test:id#length").unwrap(),
            sketch: SpatialSketchId::mint("synthetic:test:id#spatial").unwrap(),
            definition: SpatialSketchConstraintDefinition::LineLength {
                entity: SpatialSketchEntityId::mint("synthetic:test:id#line").unwrap(),
                parameter: crate::record_ids::neutral_parameter_id(parameter),
            },
            driving: None,
            native_ref: None,
        }],
        ..Sketches::default()
    };
    let losses = projection_losses(&native, &sketches);
    assert!(losses
        .iter()
        .all(|loss| loss.code != F3dLossCode::DimensionUnprojected.kind()));
}

#[test]
fn a_companion_without_a_typed_frame_is_charged_by_name() {
    let native = dimension();
    let companions = |sketches: &Sketches| {
        let mut report = report();
        super::super::report_unresolved_dimension_companions(
            &mut report,
            &super::super::unresolved_dimension_companions(
                &super::super::DimensionCompanionSources {
                    parameters: &native.design_parameters,
                    owners: &native.design_parameter_owners,
                    companions: &native.design_parameter_companions,
                    locus_pairs: &native.design_dimension_locus_pairs,
                    annotation_frames: &native.design_dimension_annotation_frames,
                    locus_groups: &native.design_dimension_locus_groups,
                    null_locus_pairs: &native.design_dimension_null_locus_pairs,
                    recipe_records: &native.design_dimension_recipe_records,
                },
                sketches,
            ),
        );
        report.losses
    };
    let id = native.design_parameter_companions[0].id();
    let losses = companions(&Sketches::default());
    assert_names_one(&losses, F3dLossCode::DimensionCompanionUntyped, id);
    assert_eq!(losses.len(), 1);

    let stated = Sketches {
        constraints: vec![SketchConstraint {
            definition: SketchConstraintDefinition::Radius {
                entity: SketchEntityId::mint("synthetic:test:id#entity").unwrap(),
                parameter: ParameterId::mint("synthetic:test:id#parameter").unwrap(),
            },
            ..native_constraint(Some(id))
        }],
        ..Sketches::default()
    };
    assert!(companions(&stated).is_empty());
}

#[test]
fn a_history_record_without_a_frame_is_charged_by_its_history() {
    let mut history = crate::test_support::history::history(
        "f3d:Breps.BlobParts/BREP.input:asm-history#1".into(),
        0,
        None,
        false,
        Vec::new(),
    );
    history.framing_errors = vec!["record 7 is cut".into()];
    let mut native = F3dNative::default();
    native.asm_histories = vec![history];
    let losses = projection_losses(&native, &Sketches::default());
    let charged = losses
        .iter()
        .filter(|loss| loss.code == F3dLossCode::HistoryRecordFramingFailed.kind())
        .collect::<Vec<_>>();
    let [loss] = charged.as_slice() else {
        panic!("one framing loss: {losses:?}");
    };
    assert!(
        loss.message.contains(&native.asm_histories[0].id),
        "{}",
        loss.message
    );
}

#[test]
fn body_map_losses_name_only_the_pairs_they_count() {
    let binding = |offset| {
        crate::test_support::body_map_fixture::resolved_body_binding(
            "Design/BulkStream.dat",
            offset,
            offset + 1,
            "BREP.input",
            "synthetic:test:body#1",
        )
    };
    let mut unresolved = binding(10);
    unresolved.body = None;
    let mut history_only = binding(30);
    history_only.body = None;
    history_only.history_only = true;
    let mut native = F3dNative::default();
    native.design_body_bindings = vec![binding(50), unresolved, history_only];
    let losses = projection_losses(&native, &Sketches::default());
    for (code, named, excluded) in [
        (F3dLossCode::DesignBodyBindingUnresolved, 1, 2),
        (F3dLossCode::HistoryOnlyBodyOmitted, 2, 1),
    ] {
        let loss = names_one(&losses, code, native.design_body_bindings[named].id());
        assert!(!loss
            .message
            .contains(native.design_body_bindings[excluded].id()));
        assert!(!loss.message.contains(native.design_body_bindings[0].id()));
    }
    assert_eq!(losses.len(), 2);
}

#[test]
fn a_canvas_with_a_zero_flag_names_only_the_assumed_image() {
    let canvas = |id: &str, flag: bool| {
        let mut wire = crate::test_support::canvas::canvas_wire_fixture();
        for (field, value) in wire.as_object_mut().unwrap() {
            if field == "geometry_byte_offset" {
                continue;
            }
            if field.ends_with("_offset") || field == "geometry_frame_length" {
                *value = (value.as_u64().unwrap() - 1).into();
            } else if field == "boundary_coordinate_offsets" {
                for offset in value.as_array_mut().unwrap() {
                    *offset = (offset.as_u64().unwrap() - 1).into();
                }
            }
        }
        let mut prologue = [0; 14];
        prologue[10] = 1;
        prologue[13] = 1;
        wire["geometry_prologue"] =
            cadmpeg_core::json!(cadmpeg_ir::native::bytes::NativeBytes::from(prologue));
        wire["second_boundary_flag"] = flag.into();
        wire["id"] = id.into();
        cadmpeg_core::serde_erase::json::from_value(wire).unwrap()
    };
    let mut native = F3dNative::default();
    native.design_canvas_images = vec![
        canvas("f3d:native:canvas#0", true),
        canvas("f3d:native:canvas#1", false),
    ];
    let losses = projection_losses(&native, &Sketches::default());
    let loss = names_one(
        &losses,
        F3dLossCode::ReferenceImageFlagAssumed,
        &native.design_canvas_images[1].id,
    );
    assert_eq!(loss.severity, Severity::Info);
    assert!(!loss.message.contains(&native.design_canvas_images[0].id));
}

#[test]
fn an_unrepaired_edge_reference_names_its_record() {
    let reference = cadmpeg_f3d_native::records::references::LostEdgeReference::new(
        "f3d:native:lost-edge-reference#0".into(),
        0,
        "256".into(),
        10,
        "257".into(),
        11,
    )
    .unwrap();
    let id = reference.id.clone();
    let mut native = F3dNative::default();
    native.lost_edge_references.push(reference);
    let losses = projection_losses(&native, &Sketches::default());
    names_one(&losses, F3dLossCode::EdgeReferenceLostUnrepaired, &id);
}
