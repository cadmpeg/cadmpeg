// SPDX-License-Identifier: Apache-2.0

use std::collections::{BTreeSet, HashMap};

use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::design::evaluation::EvaluationStatus;
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::design::ops::shared::Limit;
use cadmpeg_ir::design::ops::sketch::{
    EntityDefinition, EntityForm, Sketch, SketchEntity, SketchPlane, SketchSolve,
};
use cadmpeg_ir::design::options::{Boolean, BooleanOp, SymmetricMeasure};
use cadmpeg_ir::design::selection::{PickTarget, Picks, Selection, SetSelection, Witness};
use cadmpeg_ir::geometry::analytic::PlaneSurface;
use cadmpeg_ir::geometry::InlineSurface;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::Exactness;

use super::*;
use crate::design_v11::body::tests::unclosed_groups::with_unclosed;
use crate::design_v11::body::tests::{
    datum, entity, face_operand, group, names, noted_with, picks, reference, scope, state,
    work_plane, Document, Stated, STREAM,
};
use crate::records::feature::input_state::DesignInputEntity;
use crate::records::feature::path_features::pipe::BODY_GUID;
use crate::records::feature::scope::{DesignParameterScope, DesignScopePayload};
use crate::records::feature::swept_selection::{DesignSelectedProfile, DesignSweptSelection};
use crate::records::sketch_placement::{
    DesignSketchFrame, DesignSketchFrameForm, DesignSketchPlacement,
};
use crate::records::topology::construction::{
    DesignConstructionOperandRole, DesignGroupEntity, DesignGroupSelection,
};
use crate::records::topology::extrude_selection::{
    DesignExtrudeFaceEncoding, DesignExtrudeFaceRole, DesignOperandRole,
};
use crate::records::topology::sketch_profile::{
    DesignSketchProfileOperand, DesignSketchProfileOperandDraft,
};
use crate::test_support::design_type_row;
use crate::test_support::extrusion::prologue;

const LENGTH: ValueKind = ValueKind::Quantity(Quantity::LENGTH);
const ANGLE: ValueKind = ValueKind::Quantity(Quantity::ANGLE);

#[derive(Clone, Copy)]
struct Form {
    extent: DesignExtrudeExtent,
    operation: DesignExtrudeOperation,
    start: DesignExtrudeStart,
    reversed: bool,
}

const DISTANCE: Form = Form {
    extent: DesignExtrudeExtent::OneSidedDistance,
    operation: DesignExtrudeOperation::NewBody,
    start: DesignExtrudeStart::ProfilePlane,
    reversed: false,
};

fn to(extent: DesignExtrudeExtent) -> Form {
    Form { extent, ..DISTANCE }
}

fn stored(form: Form) -> DesignExtrudeScope {
    let mut stored = prologue(form.extent, form.start);
    let DesignExtrudePrologue::ReferenceAware {
        operation,
        direction_reversed,
        ..
    } = &mut stored
    else {
        panic!("the prologue of a new body is reference aware");
    };
    *operation = form.operation;
    *direction_reversed = form.reversed;
    DesignExtrudeScope {
        extrude_prologue: Some(stored),
        ..DesignExtrudeScope::default()
    }
}

fn extrusion(stored: DesignExtrudeScope) -> DesignParameterScope {
    scope(DesignScopePayload::Extrude(Some(stored)))
}

/// An extrusion with a profile group whose one member is at 101.
fn document(form: Form) -> Document {
    with(extrusion(stored(form)))
}

fn with(scope: DesignParameterScope) -> Document {
    Document::new([scope]).groups([group(0, 100, &[101], DesignOperandRole::PROFILE)])
}

fn number(value: f64) -> ParameterValue {
    ParameterValue::Number(FiniteReal::new(value).unwrap())
}

fn length(document: Document, role: &str, value: f64) -> Document {
    document.parameter(role, LENGTH, number(value))
}

fn angle(document: Document, role: &str, value: f64) -> Document {
    document.parameter(role, ANGLE, number(value))
}

fn extrude(stated: &Stated) -> &Extrude {
    let FeatureOperation::Extrude(extrude) = &stated.operation else {
        panic!("expected an extrusion")
    };
    extrude
}

fn reversed(stated: &Stated) -> Option<bool> {
    match &extrude(stated).direction {
        Some(ExtrudeDirection::ProfileNormal {
            reversed: Some(Dimension::Literal(reversed)),
        }) => Some(*reversed),
        _ => None,
    }
}

/// The start and the end of the span.
fn limits(stated: &Stated) -> (&Limit<Length>, &Limit<Length>) {
    let Some(Span::Between { start, end }) = &extrude(stated).span else {
        panic!("expected two limits")
    };
    (start, end)
}

fn parameter<T>(ordinal: usize) -> Dimension<T> {
    Dimension::Parameter(ParameterId::mint(format!("f3d:model:parameter#{ordinal}")).unwrap())
}

fn negated<T>(ordinal: usize) -> Dimension<T> {
    Dimension::Negated(ParameterId::mint(format!("f3d:model:parameter#{ordinal}")).unwrap())
}

fn literal(value: f64) -> Limit<Length> {
    Limit::Amount(Dimension::Literal(Length::new(value).unwrap()))
}

fn faces(
    ordinal: u32,
    record: u32,
    member: u32,
    usage: DesignExtrudeFaceRole,
) -> DesignConstructionOperandGroup {
    let mut group = group(ordinal, record, &[member], DesignOperandRole::FACES);
    group.operand_role = DesignConstructionOperandRole::ExtrudeFaces {
        encoding: DesignExtrudeFaceEncoding::Faces,
        usage,
    };
    group
}

fn end(ordinal: u32, record: u32, member: u32) -> DesignConstructionOperandGroup {
    faces(ordinal, record, member, DesignExtrudeFaceRole::Termination)
}

/// An extrusion of the sketch on the xy plane, with a plane face of slot 7 at
/// the operand record 121. `normal` is the normal of the face's plane.
fn over_face(form: Form, normal: Vector3, reversed: bool) -> Document {
    over_face_at(8.0, form, normal, reversed)
}

/// [`over_face`] with the face at `z` mm.
fn over_face_at(z: f64, form: Form, normal: Vector3, reversed: bool) -> Document {
    let mut extrusion = extrusion(stored(form));
    let profile = DesignSketchProfileOperand::try_new(DesignSketchProfileOperandDraft {
        sketch_absent: false,
        text_record_index: None,
        selection_unread: false,
        scope_reference_ordinal: 0,
        record_index: 101,
        byte_offset: 300,
        class_tag: "308".to_owned().try_into().unwrap(),
        asset_id: "e72ed0d8-58b4-4b8e-800d-5eaeea9c0c4b"
            .to_owned()
            .try_into()
            .unwrap(),
        asset_id_offset: 330,
        entity_id: "0_42".to_owned().try_into().unwrap(),
        entity_reference_offset: 420,
        compact_tail_flags: None,
        region_selection: None,
        paired_class_tag: "259".to_owned().try_into().unwrap(),
        paired_byte_offset: 520,
    });
    extrusion.extrude_mut().unwrap().extrude_profile = Some(profile.unwrap());
    extrusion
        .try_edit(|draft| {
            draft.previous_history_state_id = Some(4);
            draft.layout_fixture_tail();
        })
        .unwrap();
    let mut document = with(extrusion);
    document
        .records
        .design_sketch_placements
        .push(DesignSketchPlacement {
            frame: DesignSketchFrame::new(0, DesignSketchFrameForm::ScopeCompact).unwrap(),
            id: format!("{STREAM}:placement#42"),
            scope_record_index: None,
            entity_id: "0_42".to_owned().try_into().unwrap(),
            visibility: None,
            class_tag: "256".to_owned().try_into().unwrap(),
            record_index: 42,
            paired_class_tag: "257".to_owned().try_into().unwrap(),
            display_name: None,
        });
    document
        .records
        .design_face_operands
        .push(face_operand(121, 7));
    let across = Vector3::new(0.0, 1.0, 0.0);
    let plane = PlaneSurface::try_new(Point3::new(0.0, 0.0, z), normal, across).unwrap();
    let face = DesignInputEntity {
        entity: DesignGroupEntity::Face,
        slot: 7,
        witness: Witness {
            surface: Some(InlineSurface::Plane(plane)),
            ..Witness::default()
        },
        reversed,
        plain_edge: false,
    };
    document.records.design_parameter_scopes[0].input_states = vec![state(4, vec![face])];
    document
}

/// The sketch of [`over_face`], with the one entity `rim`.
pub(in crate::design_v11) fn add_sketch(document: &mut Document) -> SketchId {
    let placement = &document.records.design_sketch_placements[0];
    let sketch = crate::record_ids::neutral_sketch_id(placement);
    document.sketches.records = vec![Sketch {
        loops: Vec::new(),
        id: sketch.clone(),
        owner: document.id(),
        name: None,
        plane: SketchPlane::Block,
        origin: None,
        solve: SketchSolve {
            state: None,
            status: EvaluationStatus::Current,
        },
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
        native_ref: None,
    }];
    document.sketches.entities = vec![SketchEntity {
        id: SketchEntityId::mint("f3d:model:sketch-entity#rim").unwrap(),
        sketch: sketch.clone(),
        definition: EntityDefinition::Defined {
            form: Box::new(EntityForm::Native(cadmpeg_core::nonblank_literal!(
                "f3d:rim"
            ))),
            solved: None,
        },
        roles: Vec::new(),
        construction: None,
        centerline: None,
        native: None,
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
        native_ref: None,
    }];
    sketch
}

const UP: Vector3 = Vector3 {
    x: 0.0,
    y: 0.0,
    z: 1.0,
};

fn target(limit: &Limit<Length>) -> (&SetSelection, Option<&LimitOffset>) {
    let Limit::ToGeometry { target, offset, .. } = limit else {
        panic!("expected a target")
    };
    (target, offset.as_ref())
}

#[test]
fn a_distance_is_the_end_of_the_span_along_the_profile_normal() {
    let stated = length(document(DISTANCE), "AlongDistance", 8.0).stated();
    assert!(stated.complete());
    let extrude = extrude(&stated);
    assert_eq!(names(&extrude.profile), [101]);
    assert_eq!(reversed(&stated), Some(false));
    assert_eq!(extrude.origin, Some(ExtrudeOrigin::ProfilePlane));
    assert_eq!(
        limits(&stated),
        (&Limit::AtOrigin, &Limit::Amount(parameter(0)))
    );
    assert_eq!(extrude.output.body, Some(BodyForm::Solid));
    assert_eq!(extrude.output.boolean, Some(Boolean::NewBody));
    assert_eq!(extrude.draft, None);
}

#[test]
fn a_negative_distance_reverses_the_direction() {
    let stated = length(document(DISTANCE), "AlongDistance", -8.0).stated();
    assert!(stated.complete());
    assert_eq!(reversed(&stated), Some(true));
    assert_eq!(
        limits(&stated),
        (&Limit::AtOrigin, &Limit::Amount(negated(0)))
    );
}

#[test]
fn a_signed_distance_with_a_stored_reversal_states_no_direction() {
    let form = Form {
        reversed: true,
        ..DISTANCE
    };
    let stated = length(document(form), "AlongDistance", 8.0).stated();
    assert!(stated.marked && stated.lost("the direction"));
    assert_eq!(limits(&stated).1, &Limit::Amount(parameter(0)));
}

#[test]
fn an_owned_distance_construction_takes_its_side_from_the_prologue() {
    for side in [false, true] {
        let mut stored = stored(Form {
            reversed: side,
            ..DISTANCE
        });
        stored.fixed_extrude_parameters = Some(
            json::from_value(cadmpeg_core::json!({
                "along_distance": {
                    "carrier": "distance_construction",
                    "scalar": { "value": 0.8, "record_index": 20, "value_offset": 2 }
                }
            }))
            .unwrap(),
        );
        let stated = with(extrusion(stored)).stated();
        assert!(stated.complete());
        assert_eq!(reversed(&stated), Some(side));
        assert_eq!(limits(&stated), (&Limit::AtOrigin, &literal(8.0)));
    }
}

#[test]
fn a_profile_group_whose_member_does_not_read_is_native_with_its_loss() {
    let stated = length(document(DISTANCE), "AlongDistance", 8.0).stated();
    assert!(stated.native("profile"));
    let [pick] = picks(&extrude(&stated).profile) else {
        panic!("one pick")
    };
    assert_eq!(pick.target, PickTarget::Native { within: None });
}

#[test]
fn an_unread_profile_and_distance_are_unread() {
    let stated = Document::new([extrusion(stored(DISTANCE))]).stated();
    assert!(!stated.marked);
    assert!(stated.lost("the profile selection, a distance of the extent"));
    let extrude = extrude(&stated);
    assert_eq!(extrude.profile.picks, Picks::Unread);
    assert_eq!(limits(&stated), (&Limit::AtOrigin, &Limit::Unread));
}

#[test]
fn an_extrusion_without_a_prologue_states_no_operation() {
    let stated = with(extrusion(DesignExtrudeScope::default())).stated();
    assert!(matches!(
        stated.operation,
        FeatureOperation::Unresolved { .. }
    ));
}

/// Side one ends at its distance along the profile normal and side two at the
/// negative of its distance. Material lies between the two ends.
#[test]
fn two_distances_give_the_two_ends_of_the_span() {
    for (a, b, back, start, end) in [
        (8.0, 3.0, false, parameter(1), parameter(0)),
        (-8.0, -3.0, true, negated(1), negated(0)),
        (8.0, -3.0, false, parameter(1), parameter(0)),
        (-8.0, 3.0, true, negated(1), negated(0)),
        (3.0, -8.0, false, negated(0), negated(1)),
        (-3.0, 8.0, true, parameter(0), parameter(1)),
        (0.0, 3.0, true, parameter(0), parameter(1)),
    ] {
        let document = document(to(DesignExtrudeExtent::TwoSidedDistance));
        let document = length(document, "AlongDistance", a);
        let stated = length(document, "AgainstDistance", b).stated();
        assert!(stated.complete());
        assert_eq!(reversed(&stated), Some(back), "{a} {b}");
        let expected = (&Limit::Amount(start), &Limit::Amount(end));
        assert_eq!(limits(&stated), expected, "{a} {b}");
    }
}

#[test]
fn signed_distance_lanes_on_opposite_sides_project_two_sides() {
    for (along, against, first_length, second_length, back) in [
        (4.4, 3.7, 44.0, 37.0, false),
        (-4.4, -3.7, 44.0, 37.0, true),
    ] {
        let mut record = stored(to(DesignExtrudeExtent::TwoSidedDistance));
        record.fixed_extrude_parameters = Some(
            json::from_value(cadmpeg_core::json!({
                "along_distance": {
                    "carrier": "fixed_scalar",
                    "scalar": { "value": along, "record_index": 11, "value_offset": 0 }
                },
                "against_distance": { "value": against, "record_index": 17, "value_offset": 0 }
            }))
            .unwrap(),
        );
        let stated = with(extrusion(record)).stated();
        assert!(stated.complete());
        assert_eq!(reversed(&stated), Some(back));
        assert_eq!(
            limits(&stated),
            (&literal(second_length), &literal(first_length))
        );
    }
}

#[test]
fn zero_first_side_takes_its_direction_from_the_second_side_sign() {
    for (against, back) in [(-3.7, false), (3.7, true)] {
        let document = document(to(DesignExtrudeExtent::TwoSidedDistance));
        let document = length(document, "AlongDistance", 0.0);
        let stated = length(document, "AgainstDistance", against).stated();
        assert!(stated.complete());
        assert_eq!(reversed(&stated), Some(back));
        let end = if back { parameter(1) } else { negated(1) };
        let start = if back { parameter(0) } else { negated(0) };
        assert_eq!(
            limits(&stated),
            (&Limit::Amount(start), &Limit::Amount(end))
        );
    }
}

#[test]
fn a_symmetric_distance_keeps_the_stored_number_and_records_its_measure() {
    use crate::records::feature::extrude::{DesignExtrudeDistanceTail, DesignExtrudeMeasurement};

    let unstated_code = F3dLossCode::FeatureExtrudeSymmetricMeasureUnstated.kind();
    let unstated_doc = document(to(DesignExtrudeExtent::SymmetricDistance));
    let unstated_stated = length(unstated_doc, "AlongDistance", 8.0).stated();
    assert!(!unstated_stated.marked);
    assert!(unstated_stated
        .losses
        .iter()
        .any(|loss| loss.code == unstated_code));
    assert_eq!(
        extrude(&unstated_stated).span,
        Some(Span::Symmetric {
            amount: Some(parameter(0)),
            measure: None,
            limit: None,
        })
    );

    let mut explicit_record = stored(to(DesignExtrudeExtent::SymmetricDistance));
    let Some(DesignExtrudePrologue::ReferenceAware { distance_tail, .. }) =
        explicit_record.extrude_prologue.as_mut()
    else {
        panic!("reference-aware prologue");
    };
    *distance_tail = Some(DesignExtrudeDistanceTail {
        target_option: 1,
        target_option_offset: 0,
        measurement: DesignExtrudeMeasurement::WholeTravel,
        measurement_offset: 0,
    });
    let explicit_doc = with(extrusion(explicit_record));
    let explicit_stated = length(explicit_doc, "AlongDistance", 8.0).stated();
    assert!(!explicit_stated.marked && !explicit_stated.lost(""));
    assert_eq!(
        extrude(&explicit_stated).span,
        Some(Span::Symmetric {
            amount: Some(parameter(0)),
            measure: Some(SymmetricMeasure::Total),
            limit: None,
        })
    );

    let unread = super::tests::document(to(DesignExtrudeExtent::SymmetricDistance)).stated();
    assert!(unread.marked && unread.lost("the distance of the extent"));
    assert_eq!(
        extrude(&unread).span,
        Some(Span::Symmetric {
            amount: None,
            measure: None,
            limit: None,
        })
    );
}

#[test]
fn extents_through_the_target_bodies_have_no_amount() {
    for (extent, start, end) in [
        (
            DesignExtrudeExtent::OneSidedThroughAll,
            Limit::AtOrigin,
            Limit::ThroughAll,
        ),
        (
            DesignExtrudeExtent::OneSidedThroughNext,
            Limit::AtOrigin,
            Limit::Next,
        ),
        (
            DesignExtrudeExtent::TwoSidedThroughAll,
            Limit::ThroughAll,
            Limit::ThroughAll,
        ),
        (
            DesignExtrudeExtent::SymmetricThroughAll,
            Limit::ThroughAll,
            Limit::ThroughAll,
        ),
    ] {
        let stated = document(Form {
            reversed: true,
            ..to(extent)
        })
        .stated();
        assert!(stated.complete());
        assert_eq!(reversed(&stated), Some(true));
        assert_eq!(limits(&stated), (&start, &end));
    }
    let document = document(to(DesignExtrudeExtent::TwoSidedDistanceThroughAll));
    let stated = length(document, "AlongDistance", 8.0).stated();
    assert_eq!(
        limits(&stated),
        (&Limit::ThroughAll, &Limit::Amount(parameter(0)))
    );
}

#[test]
fn a_target_is_the_members_of_its_group_with_the_stored_extent_word() {
    let stated = document(to(DesignExtrudeExtent::OneSidedToFace))
        .groups([end(1, 120, 121)])
        .stated();
    assert!(stated.complete());
    let (start, end) = limits(&stated);
    assert_eq!(start, &Limit::AtOrigin);
    let (faces, offset) = target(end);
    assert_eq!((names(faces), offset), (vec![121], None));
    assert_eq!(
        extrude(&stated).native_options[&cadmpeg_ir::codec_name!("f3d:extent_word")],
        NativeOption::Integer(Dimension::Literal(2))
    );
}

#[test]
fn a_body_target_names_the_operand_and_the_faces_that_it_selects() {
    let mut document = over_face(to(DesignExtrudeExtent::OneSidedToFace), UP, false);
    document.records.design_face_operands.clear();
    let mut body = group(1, 120, &[121], DesignOperandRole::ROLE_0X5);
    body.selected = Some(DesignGroupSelection {
        entity: DesignGroupEntity::Face,
        state_id: 4,
        member_slots: vec![None],
        slots: vec![7],
        inferred: false,
        member_evidence: Vec::new(),
    });
    let stated = document.groups([body]).stated();
    let (faces, _) = target(limits(&stated).1);
    let Picks::Rule {
        terms,
        resolved: Some(resolved),
        ..
    } = &faces.picks
    else {
        panic!("expected a rule")
    };
    assert_eq!(terms[0].seeds.as_slice().len(), 1);
    assert!(resolved.as_slice()[0].witness.is_some());
}

/// A start face and a target face carry the surface of the face slot that
/// their operand selects in the state before the feature, and no surface
/// where the operand selects no slot.
#[test]
fn start_and_target_faces_carry_the_witness_of_their_input_face() {
    let surface =
        |faces: &SetSelection| picks(faces)[0].witness.as_ref().map(|w| w.surface.clone());
    let plane = Some(Some(InlineSurface::Plane(
        PlaneSurface::try_new(Point3::new(0.0, 0.0, 8.0), UP, Vector3::new(0.0, 1.0, 0.0)).unwrap(),
    )));
    let target_form = to(DesignExtrudeExtent::OneSidedToFace);
    let start_form = Form {
        start: DesignExtrudeStart::FromFace,
        ..DISTANCE
    };
    for slots in [vec![7], Vec::new()] {
        let expected = if slots.is_empty() {
            None
        } else {
            plane.clone()
        };
        let mut document = over_face(target_form, UP, false);
        document.records.design_face_operands[0].resolved_face_slots = slots.clone();
        let stated = document.groups([end(1, 120, 121)]).stated();
        assert_eq!(surface(target(limits(&stated).1).0), expected);

        let mut document = over_face(start_form, UP, false);
        document.records.design_face_operands[0].resolved_face_slots = slots;
        let document = document.groups([faces(1, 120, 121, DesignExtrudeFaceRole::Start)]);
        let stated = length(document, "AlongDistance", 8.0).stated();
        let Some(ExtrudeOrigin::Faces { faces, .. }) = &extrude(&stated).origin else {
            panic!("expected start faces")
        };
        assert_eq!(surface(faces), expected);
    }
}

#[test]
fn two_targets_end_the_two_sides_in_the_order_of_their_references() {
    let form = to(DesignExtrudeExtent::TwoSidedToFaces);
    let both = [end(1, 120, 121), end(2, 130, 131)];
    let stated = document(form).groups(both).stated();
    assert!(stated.complete());
    let (start, end) = limits(&stated);
    assert_eq!(names(target(start).0), [131]);
    assert_eq!(names(target(end).0), [121]);
    let stated = document(form).stated();
    assert!(!stated.marked);
    assert_eq!(limits(&stated), (&Limit::Unread, &Limit::Unread));
}

#[test]
fn a_target_and_a_distance_end_the_two_sides() {
    let document = |extent| document(to(extent)).groups([end(1, 120, 121)]);
    let face = document(DesignExtrudeExtent::TwoSidedTargetToDistanceOptionZero);
    let stated = length(face, "AgainstDistance", -3.0).stated();
    let (start, end) = limits(&stated);
    assert_eq!(start, &Limit::Amount(negated(0)));
    assert_eq!(names(target(end).0), [121]);
    let distance = document(DesignExtrudeExtent::TwoSidedDistanceToFace);
    let stated = length(distance, "AlongDistance", 8.0).stated();
    let (start, end) = limits(&stated);
    assert_eq!(names(target(start).0), [121]);
    assert_eq!(end, &Limit::Amount(parameter(0)));
    let stated = document(DesignExtrudeExtent::TwoSidedThroughAllToFace).stated();
    let (start, end) = limits(&stated);
    assert_eq!(names(target(start).0), [121]);
    assert_eq!(end, &Limit::ThroughAll);
}

#[test]
fn a_work_plane_target_and_start_are_planes() {
    let plane = work_plane(40);
    let form = Form {
        start: DesignExtrudeStart::FromFace,
        ..to(DesignExtrudeExtent::OneSidedToFace)
    };
    let stated = Document::new([extrusion(stored(form)), plane.clone()])
        .groups([
            group(0, 100, &[101], DesignOperandRole::PROFILE),
            faces(1, 120, 121, DesignExtrudeFaceRole::Start),
            end(2, 130, 131),
        ])
        .entities([entity(121, 39, None), entity(131, 39, None)])
        .stated();
    assert!(stated.complete());
    let Some(ExtrudeOrigin::Plane(start)) = &extrude(&stated).origin else {
        panic!("expected a start plane")
    };
    let Limit::ToPlane(end) = limits(&stated).1 else {
        panic!("expected a target plane")
    };
    for (record, at) in [(121, start), (131, end)] {
        let selection = reference(&at.inputs[0]);
        assert_eq!(names(selection), [record]);
        let Picks::Named(picks) = &selection.picks else {
            panic!("expected picks")
        };
        assert_eq!(picks.as_slice()[0].target, datum(&plane));
        assert_eq!(
            at.resolved.as_ref().unwrap().origin.get(),
            Point3::new(5.0, 0.0, 0.0)
        );
    }
}

/// The stored offset runs along the outward normal of the target face, and the
/// offset of a limit runs the way that the limit is measured.
#[test]
fn the_offset_of_a_target_is_positive_the_way_its_limit_is_measured() {
    for (normal_reversed, back, expected) in [
        (false, false, parameter(0)),
        (true, false, negated(0)),
        (false, true, negated(0)),
        (true, true, parameter(0)),
    ] {
        let form = Form {
            reversed: back,
            ..to(DesignExtrudeExtent::OneSidedToFace)
        };
        let z = if back { -8.0 } else { 8.0 };
        let document = over_face_at(z, form, UP, normal_reversed).groups([end(1, 120, 121)]);
        let stated = length(document, "Side1Offset", 2.0).stated();
        assert_eq!(reversed(&stated), Some(back));
        assert!(!stated.noted(F3dLossCode::FeatureExtrudeTargetOffsetAssumed));
        let offset = target(limits(&stated).1).1;
        assert_eq!(offset, Some(&LimitOffset::Distance(expected)));
    }
}

#[test]
fn the_offset_of_a_target_of_no_known_side_is_an_option() {
    let document = document(to(DesignExtrudeExtent::OneSidedToFace)).groups([end(1, 120, 121)]);
    let stated = length(document, "Side1Offset", 2.0).stated();
    assert!(!stated.marked && stated.lost("the side of a target offset"));
    assert_eq!(target(limits(&stated).1).1, None);
    assert_eq!(
        extrude(&stated).native_options[&cadmpeg_ir::codec_name!("f3d:Side1Offset")],
        NativeOption::Length(parameter(0))
    );
}

#[test]
fn a_start_offset_runs_along_the_direction() {
    let form = Form {
        start: DesignExtrudeStart::OffsetProfilePlane,
        ..DISTANCE
    };
    for (distance, expected) in [(8.0, parameter(0)), (-8.0, negated(0))] {
        let document = length(document(form), "ProfileOffset", 2.0);
        let stated = length(document, "AlongDistance", distance).stated();
        assert!(stated.complete());
        let origin = extrude(&stated).origin.as_ref();
        assert_eq!(origin, Some(&ExtrudeOrigin::Offset(expected)));
    }
    let stated = length(document(form), "AlongDistance", 8.0).stated();
    assert!(stated.marked && stated.lost("the start offset"));
}

/// The stored offset runs along the outward normal of the start face.
#[test]
fn the_offset_of_a_start_face_runs_along_the_direction() {
    let form = Form {
        start: DesignExtrudeStart::FromFace,
        ..DISTANCE
    };
    let inclined = Vector3::new(0.8, 0.0, 0.6);
    let inclined_offset = Dimension::Literal(Length::new(2.0 / 0.6).unwrap());
    for (normal, reversed, distance, expected) in [
        (UP, false, 8.0, parameter(0)),
        (UP, true, 8.0, negated(0)),
        (UP, false, -8.0, negated(0)),
        (inclined, false, 8.0, inclined_offset),
    ] {
        let start = faces(1, 120, 121, DesignExtrudeFaceRole::Start);
        let document = over_face(form, normal, reversed).groups([start]);
        let document = length(document, "ProfileOffset", 2.0);
        let stated = length(document, "AlongDistance", distance).stated();
        assert!(stated.complete());
        assert!(!stated.noted(F3dLossCode::FeatureExtrudeStartOffsetDirectionAssumed));
        let Some(ExtrudeOrigin::Faces { faces, offset }) = &extrude(&stated).origin else {
            panic!("expected start faces")
        };
        assert_eq!(names(faces), [121]);
        assert_eq!(*offset, Some(expected));
    }
    let form = Form {
        operation: DesignExtrudeOperation::Cut,
        ..form
    };
    let stated = length(document(form), "AlongDistance", 8.0).stated();
    assert!(!stated.marked && stated.lost("the start faces"));
}

#[test]
fn the_taper_of_added_material_is_its_negated_angle() {
    let one = |form| {
        let document = length(document(form), "AlongDistance", 8.0);
        angle(document, "TaperAngle", 0.1).stated()
    };
    let stated = one(DISTANCE);
    assert!(stated.complete());
    let draft = ExtrudeDraft {
        end: Some(negated(1)),
        start: None,
        neutral: Some(DraftNeutral::Origin),
        holes: Some(HoleDraft::WithRegion),
    };
    assert_eq!(extrude(&stated).draft, Some(draft.clone()));
    let stated = one(to(DesignExtrudeExtent::SymmetricDistance));
    assert_eq!(extrude(&stated).draft, Some(draft.clone()));
    let document = length(
        document(to(DesignExtrudeExtent::TwoSidedDistance)),
        "AlongDistance",
        8.0,
    );
    let document = length(document, "AgainstDistance", 3.0);
    let document = angle(document, "TaperAngle", 0.1);
    let stated = angle(document, "Side2TaperAngle", 0.2).stated();
    assert_eq!(
        extrude(&stated).draft,
        Some(ExtrudeDraft {
            end: Some(negated(2)),
            start: Some(negated(3)),
            ..draft
        })
    );
}

/// A wall-thickness parameter whose owner record is `owner`.
fn wall(document: Document, role: &str, owner: u32, value: f64) -> Document {
    let mut document = length(document, role, value);
    let native = format!("{STREAM}:design-parameter#{}", owner - 1);
    let index = document.parameters.len() - 1;
    document.parameters[index].native_ref = cadmpeg_ir::native::native_record_id(native.clone());
    document.places.insert(
        native,
        crate::design_v11::parameters::OwnerPlace {
            list: (STREAM.to_owned(), crate::design_v11::body::tests::SCOPE),
            ordinal: 0,
            owner_index: owner,
            evaluated: FiniteReal::new(value / 10.0).unwrap(),
        },
    );
    document
}

/// An extrusion of `form` with the thin-wall block `thin` and the location
/// and the wall owner of each side.
fn walled(
    form: Form,
    thin: bool,
    sides: [(DesignExtrudeWallLocation, Option<u32>); 2],
) -> Document {
    let mut stored = stored(form);
    stored.extrude_walls = Some(DesignExtrudeWalls {
        thin,
        thin_offset: 0,
        sides: sides.map(
            |(location, owner)| crate::records::feature::extrude::DesignExtrudeWall {
                location,
                location_offset: 0,
                owner,
            },
        ),
    });
    with(extrusion(stored))
}

fn body(stated: &Stated) -> Option<&BodyForm> {
    extrude(stated).output.body.as_ref()
}

#[test]
fn a_thin_extrusion_states_its_wall_and_keeps_the_side_of_a_native_profile() {
    use DesignExtrudeWallLocation::{Center, Side1, Side2};
    let one = length(
        walled(DISTANCE, true, [(Side1, Some(20)), (Side1, None)]),
        "AlongDistance",
        8.0,
    );
    let stated = wall(one, "Side1WallThickness", 20, 1.0).stated();
    assert!(
        !stated.noted(F3dLossCode::FeatureDesignOperandOmitted),
        "{:?}",
        stated.losses
    );
    assert_eq!(
        body(&stated),
        Some(&BodyForm::Thin(ThinWall::new(Thickness::OneSide {
            value: Some(parameter(1)),
            side: Some(WallSide::Native(cadmpeg_core::nonblank_literal!(
                "f3d:side1_wall_location"
            ))),
        })))
    );
    assert_eq!(
        extrude(&stated).native_options[&cadmpeg_ir::codec_name!("f3d:side1_wall_location")],
        NativeOption::Integer(Dimension::Literal(0))
    );

    let symmetric = length(
        walled(
            to(DesignExtrudeExtent::SymmetricDistance),
            true,
            [(Center, Some(20)), (Side1, None)],
        ),
        "AlongDistance",
        8.0,
    );
    let stated = wall(symmetric, "Side1WallThickness", 20, 1.0).stated();
    assert_eq!(
        body(&stated),
        Some(&BodyForm::Thin(ThinWall::new(Thickness::Symmetric(
            parameter(1)
        ))))
    );

    let two = walled(
        to(DesignExtrudeExtent::TwoSidedDistance),
        true,
        [(Center, Some(20)), (Side2, Some(30))],
    );
    let two = length(length(two, "AlongDistance", 5.0), "AgainstDistance", 3.0);
    let two = wall(
        wall(two, "Side1WallThickness", 20, 1.0),
        "Side2WallThickness",
        30,
        2.0,
    );
    let stated = two.stated();
    let Some(BodyForm::Thin(thin)) = body(&stated) else {
        panic!("expected a thin wall: {:?}", body(&stated))
    };
    assert_eq!(thin.thickness, Thickness::Symmetric(parameter(2)));
    assert!(matches!(
        &thin.start,
        Some(Thickness::OneSide { value: Some(value), side: Some(WallSide::Native(_)) })
            if *value == parameter(3)
    ));
}

#[test]
fn a_wall_that_its_slot_does_not_name_is_not_stated() {
    let document = walled(
        DISTANCE,
        true,
        [
            (DesignExtrudeWallLocation::Side1, Some(21)),
            (DesignExtrudeWallLocation::Side1, None),
        ],
    );
    let document = length(document, "AlongDistance", 8.0);
    let stated = wall(document, "Side1WallThickness", 20, 1.0).stated();
    assert!(stated.lost("the wall thickness"));
    assert_eq!(body(&stated), None);
}

#[test]
fn an_extrusion_with_no_wall_is_solid_whatever_its_wall_location() {
    let document = walled(
        DISTANCE,
        false,
        [
            (DesignExtrudeWallLocation::Center, None),
            (DesignExtrudeWallLocation::Side2, None),
        ],
    );
    let stated = length(document, "AlongDistance", 8.0).stated();
    assert!(stated.complete(), "{:?}", stated.losses);
    assert_eq!(body(&stated), Some(&BodyForm::Solid));
}

#[test]
fn the_wall_thickness_is_an_option() {
    let document = length(document(DISTANCE), "AlongDistance", 8.0);
    let stated = length(document, "Side1WallThickness", 1.0).stated();
    assert!(stated.marked && stated.lost("the wall thickness"));
    assert_eq!(
        body(&stated),
        Some(&BodyForm::Thin(ThinWall::new(Thickness::Native(
            cadmpeg_core::nonblank_literal!("f3d:wall")
        ))))
    );
    assert!(!stated.losses.iter().any(|loss| {
        loss.code == F3dLossCode::FeatureDesignOperandNative.kind()
            && loss.message.contains("f3d:Side1WallThickness")
    }));
    assert_eq!(
        extrude(&stated).native_options[&cadmpeg_ir::codec_name!("f3d:Side1WallThickness")],
        NativeOption::Length(parameter(1))
    );
}

/// A taper of a side that the extent does not have has no field.
#[test]
fn a_taper_of_no_side_is_not_stated() {
    for extent in [
        DesignExtrudeExtent::OneSidedDistance,
        DesignExtrudeExtent::SymmetricDistance,
        DesignExtrudeExtent::TwoSidedDistance,
    ] {
        let document = length(document(to(extent)), "AlongDistance", 8.0);
        let document = length(document, "AgainstDistance", -3.0);
        let document = angle(document, "TaperAngle", 0.1);
        let stated = angle(document, "Side2TaperAngle", 0.2).stated();
        assert!(stated.marked && stated.lost("the taper"), "{extent:?}");
        assert_eq!(extrude(&stated).draft, None);
    }
}

/// Each state that the operation does not hold marks the feature.
#[test]
fn a_stored_number_that_is_not_read_is_not_stated() {
    let document = || length(super::tests::document(DISTANCE), "AlongDistance", 8.0);
    assert!(document().stated().complete());
    let repeated = angle(angle(document(), "TaperAngle", 0.1), "TaperAngle", 0.2);
    let kind = length(document(), "TaperAngle", 0.1);
    let text = ParameterValue::Text("wide".to_owned());
    let text = document().parameter("TaperAngle", ANGLE, text);
    for document in [repeated, kind, text] {
        let stated = document.stated();
        assert!(stated.marked && stated.lost("TaperAngle"));
        assert_eq!(extrude(&stated).draft, None);
    }
    for role in ["ProfileOffset", "Side1Offset", "Side2Offset"] {
        assert!(length(document(), role, 0.0).stated().complete());
        let stated = length(document(), role, 2.0).stated();
        assert!(stated.marked && stated.lost(role));
    }
    let stated = length(document(), "AgainstDistance", 2.0).stated();
    assert!(stated.marked && stated.lost("AgainstDistance"));
    let stated = length(document(), "SideThreeOffset", 2.0).stated();
    assert!(stated.marked && stated.lost("a parameter of another role"));
}

/// A number has one value in its parameter and in its fixed lane.
#[test]
fn a_number_that_disagrees_with_its_fixed_lane_is_not_stated() {
    for (lane, marked) in [(0.1, false), (0.2, true)] {
        let mut stored = stored(DISTANCE);
        stored.fixed_extrude_parameters = Some(
            json::from_value(cadmpeg_core::json!({
                "taper_angle": { "value": lane, "record_index": 20, "value_offset": 2 }
            }))
            .unwrap(),
        );
        let document = length(with(extrusion(stored)), "AlongDistance", 8.0);
        let stated = angle(document, "TaperAngle", 0.1).stated();
        assert_eq!(stated.marked, marked);
        assert_eq!(stated.lost("TaperAngle"), marked);
    }
}

#[test]
fn a_group_that_no_limit_and_no_start_reads_is_not_stated() {
    let offset = Form {
        start: DesignExtrudeStart::OffsetProfilePlane,
        ..DISTANCE
    };
    let start = || faces(1, 120, 121, DesignExtrudeFaceRole::Start);
    let bodies = || group(1, 120, &[121], DesignOperandRole::BODIES_A);
    for (form, held, operand) in [
        (DISTANCE, start(), "the start faces"),
        (offset, start(), "the start faces"),
        (DISTANCE, end(1, 120, 121), "the end faces"),
        (DISTANCE, bodies(), "the bodies of a new body"),
    ] {
        let document = length(document(form), "AlongDistance", 8.0);
        let document = length(
            document,
            "ProfileOffset",
            if form.start == offset.start { 2.0 } else { 0.0 },
        );
        let stated = document.groups([held]).stated();
        assert!(stated.marked && stated.lost(operand), "{operand}");
    }
}

/// A group of bodies does not take the place of the face that the offset of a
/// start on no face is for.
#[test]
fn a_start_on_no_face_is_an_offset_only_before_a_face() {
    let form = Form {
        start: DesignExtrudeStart::FromFace,
        ..to(DesignExtrudeExtent::OneSidedToFace)
    };
    let bodies = group(1, 120, &[121], DesignOperandRole::ROLE_0X5);
    for (held, offset) in [(end(1, 120, 121), true), (bodies, false)] {
        let document = length(document(form), "ProfileOffset", 2.0);
        let stated = document.groups([held]).stated();
        let origin = extrude(&stated).origin.as_ref();
        assert_eq!(matches!(origin, Some(ExtrudeOrigin::Offset(_))), offset);
    }
}

/// The one group of bodies of a side that goes through all selects no start
/// face.
#[test]
fn a_start_on_no_face_before_a_through_all_side_is_an_offset() {
    let cut = Form {
        start: DesignExtrudeStart::FromFace,
        operation: DesignExtrudeOperation::Cut,
        ..to(DesignExtrudeExtent::OneSidedThroughAll)
    };
    let absent = F3dLossCode::FeatureExtrudeStartFaceAbsentAssumed;
    let bodies = group(1, 120, &[121], DesignOperandRole::ROLE_0X5);
    let mut named = group(1, 120, &[121], DesignOperandRole::ROLE_0X5);
    named.operand_role = DesignConstructionOperandRole::ExtrudeFaces {
        encoding: DesignExtrudeFaceEncoding::SelectedStart,
        usage: DesignExtrudeFaceRole::Termination,
    };
    let start = faces(1, 120, 121, DesignExtrudeFaceRole::Start);
    for (held, offset) in [(bodies, true), (named, true), (start, false)] {
        let document = length(document(cut), "ProfileOffset", 2.0);
        let stated = document.groups([held]).stated();
        assert!(!stated.lost("the end faces"));
        assert_eq!(
            extrude(&stated).origin == Some(ExtrudeOrigin::Offset(parameter(0))),
            offset
        );
        assert_eq!(charged(&stated, absent), offset);
        assert_eq!(*limits(&stated).1, Limit::ThroughAll);
    }
}

/// A group that does not close before the end faces is the start group where
/// the profile and the bodies are read. It can else be one of these.
#[test]
fn a_start_group_that_does_not_close_is_no_start_on_no_face() {
    let bodies = group(6, 140, &[141], DesignOperandRole::BODIES_A);
    for (operation, held, unclosed, offset) in [
        (DesignExtrudeOperation::NewBody, None, 110, false),
        (DesignExtrudeOperation::NewBody, None, 130, true),
        (DesignExtrudeOperation::Cut, Some(bodies), 110, false),
        (DesignExtrudeOperation::Cut, None, 110, true),
    ] {
        let form = Form {
            start: DesignExtrudeStart::FromFace,
            operation,
            ..to(DesignExtrudeExtent::OneSidedToFace)
        };
        let mut document = length(document(form), "ProfileOffset", 2.0);
        let scope = &mut document.records.design_parameter_scopes[0];
        *scope = with_unclosed(
            scope.clone(),
            &[100, 101, 110, 120, 121, 130, 140, 141],
            &[unclosed],
        );
        let stated = document
            .groups(std::iter::once(end(3, 120, 121)).chain(held))
            .stated();
        let origin = extrude(&stated).origin.as_ref();
        assert_eq!(matches!(origin, Some(ExtrudeOrigin::Offset(_))), offset);
        assert_eq!(stated.lost("the start faces"), !offset);
        assert_eq!(
            stated.noted(F3dLossCode::FeatureExtrudeStartFaceAbsentAssumed),
            offset
        );
        assert_eq!(names(target(limits(&stated).1).0), [121]);
    }
}

#[test]
fn the_offset_of_an_inclined_target_runs_along_its_normal() {
    let inclined = Vector3::new(0.8, 0.0, 0.6);
    for (reversed, expected) in [(false, parameter(0)), (true, negated(0))] {
        let form = to(DesignExtrudeExtent::OneSidedToFace);
        let document = over_face(form, inclined, reversed).groups([end(1, 120, 121)]);
        let stated = length(document, "Side1Offset", 2.0).stated();
        assert!(!stated.lost("the side of a target offset"));
        assert!(stated.noted(F3dLossCode::FeatureExtrudeTargetOffsetAssumed));
        let offset = target(limits(&stated).1).1;
        assert_eq!(offset, Some(&LimitOffset::Distance(expected)));
    }
}

/// A part of a sketch that the states show is computed. A whole sketch is what
/// the records name.
#[test]
fn a_profile_that_the_states_show_has_an_exactness() {
    let rim = SketchEntityId::mint("f3d:model:sketch-entity#rim").unwrap();
    for (inferred, exactness) in [(false, Exactness::Derived), (true, Exactness::Inferred)] {
        let mut document = length(over_face(DISTANCE, UP, false), "AlongDistance", 8.0);
        add_sketch(&mut document);
        document.records.design_parameter_scopes[0].swept_selection = Some(DesignSweptSelection {
            profile: Some(DesignSelectedProfile::Entities(vec![rim.clone()])),
            axis: None,
            axis_sense: None,
            inferred,
        });
        let stated = document.stated();
        let profile = json::to_value(&extrude(&stated).profile).unwrap();
        assert_eq!(stated.inexact(), [(profile, exactness)]);
        let mut document = length(over_face(DISTANCE, UP, false), "AlongDistance", 8.0);
        let sketch = add_sketch(&mut document);
        document.records.design_parameter_scopes[0].swept_selection = Some(DesignSweptSelection {
            profile: Some(DesignSelectedProfile::Sketch(sketch)),
            axis: None,
            axis_sense: None,
            inferred,
        });
        assert!(document.stated().marks.is_empty());
    }
}

#[test]
fn a_cut_acts_on_the_members_of_its_body_group() {
    let cut = Form {
        operation: DesignExtrudeOperation::Cut,
        ..DISTANCE
    };
    let cut = length(document(cut), "AlongDistance", 8.0);
    let targets = |stated: &Stated| match &extrude(stated).output.boolean {
        Some(Boolean::Apply {
            op: BooleanOp::Cut,
            targets: Some(Targets::Selected(targets)),
        }) => targets.clone(),
        _ => panic!("expected targets"),
    };
    let unread = cut.stated();
    assert_eq!(targets(&unread).picks, Picks::Unread);
    let stated = cut
        .groups([group(1, 140, &[141], DesignOperandRole::BODIES_A)])
        .stated();
    assert!(stated.complete());
    assert_eq!(names(&targets(&stated)), [141]);
}

/// A join with the empty state makes a new body.
#[test]
fn the_first_join_makes_a_new_body() {
    let join = Form {
        operation: DesignExtrudeOperation::Join,
        ..DISTANCE
    };
    let mut document = length(document(join), "AlongDistance", 8.0);
    document.records.design_parameter_scopes[0].input_states = vec![state(4, Vec::new())];
    let stated = document.stated();
    let extrude = extrude(&stated);
    assert_eq!(extrude.output.boolean, Some(Boolean::NewBody));
    assert_eq!(
        extrude.source_settings[&cadmpeg_ir::codec_name!("f3d:operation")],
        NativeOption::Text(Dimension::Literal(cadmpeg_core::nonblank_literal!("join")))
    );
}

#[test]
fn several_profile_groups_give_the_members_that_are_no_groups() {
    let document = Document::new([extrusion(stored(to(
        DesignExtrudeExtent::OneSidedThroughAll,
    )))])
    .groups([
        group(0, 100, &[110, 101], DesignOperandRole::PROFILE),
        group(1, 110, &[111], DesignOperandRole::PROFILE),
    ]);
    let stated = document.stated();
    assert!(stated.complete());
    assert_eq!(names(&extrude(&stated).profile), [101, 111]);
}

#[test]
fn a_profile_of_a_sketch_that_the_scope_does_not_hold_is_its_operands() {
    let mut extrusion = extrusion(stored(to(DesignExtrudeExtent::OneSidedThroughAll)));
    let sketch = cadmpeg_ir::design::ids::SketchId::mint("f3d:model:sketch#absent").unwrap();
    extrusion.swept_selection = Some(DesignSweptSelection {
        profile: Some(DesignSelectedProfile::Sketch(sketch)),
        axis: None,
        axis_sense: None,
        inferred: false,
    });
    let stated = with(extrusion).stated();
    assert_eq!(names(&extrude(&stated).profile), [101]);
}

/// A sketch profile operand that selects regions names each of them.
#[test]
fn a_profile_names_the_regions_that_its_operand_selects() {
    let mut document = over_face(DISTANCE, UP, false);
    let sketch = add_sketch(&mut document);
    let region = cadmpeg_core::json!({
        "outer": [{"entity": "f3d:model:sketch-entity#rim"}], "holes": []
    });
    let selection = cadmpeg_core::json!({
        "record_index": 11, "byte_offset": 0, "class_tag": "301", "region_count_offset": 0,
        "regions": [], "companion_class_tag": "302", "companion_byte_offset": 0
    });
    let scope = &mut document.records.design_parameter_scopes[0];
    let operand = scope.extrude_mut().unwrap().extrude_profile.as_mut();
    operand.unwrap().region_selection = Some(json::from_value(selection).unwrap());
    scope.profile_regions = json::from_value(cadmpeg_core::json!([{
        "record_index": 101, "selected": {"sketch": sketch, "regions": [region]}
    }]))
    .unwrap();
    let stated = document.stated();
    let target = &picks(&extrude(&stated).profile)[0].target;
    let PickTarget::SketchRegion {
        sketch: held,
        region: stated,
    } = target
    else {
        panic!("expected a region, got {target:?}")
    };
    assert_eq!(*held, sketch);
    assert_eq!(*stated, json::from_value(region).unwrap());
}

/// A body face that a profile group lists beside a sketch-profile operand is
/// a source of the profile, at its place in the member order.
#[test]
fn a_profile_group_of_a_face_and_a_sketch_operand_names_both() {
    for shown in [false, true] {
        for face_first in [false, true] {
            let mut document = length(over_face(DISTANCE, UP, false), "AlongDistance", 8.0);
            let sketch = add_sketch(&mut document);
            let members: &[u32] = if face_first { &[121, 101] } else { &[101, 121] };
            document.records.design_construction_operand_groups =
                vec![group(0, 100, members, DesignOperandRole::PROFILE)];
            document.records.design_parameter_scopes[0].swept_selection =
                shown.then(|| DesignSweptSelection {
                    profile: Some(DesignSelectedProfile::Sketch(sketch.clone())),
                    axis: None,
                    axis_sense: None,
                    inferred: false,
                });
            let stated = document.stated();
            let [first, second] = picks(&extrude(&stated).profile) else {
                panic!("expected two picks")
            };
            let (face, region) = if face_first {
                (first, second)
            } else {
                (second, first)
            };
            assert_eq!(face.target, PickTarget::Native { within: None });
            assert!(face.witness.is_some());
            assert_eq!(region.target, PickTarget::Sketch(sketch));
            assert!(stated.complete());
        }
    }
}

/// A member of a profile group whose record is not read stays a native pick.
#[test]
fn an_unread_member_beside_a_sketch_operand_is_a_native_pick() {
    let mut document = length(over_face(DISTANCE, UP, false), "AlongDistance", 8.0);
    let sketch = add_sketch(&mut document);
    document.records.design_construction_operand_groups = vec![
        group(0, 100, &[110, 101], DesignOperandRole::PROFILE),
        group(1, 110, &[111], DesignOperandRole::PROFILE),
    ];
    document.records.design_parameter_scopes[0].swept_selection = Some(DesignSweptSelection {
        profile: Some(DesignSelectedProfile::Sketch(sketch.clone())),
        axis: None,
        axis_sense: None,
        inferred: false,
    });
    let stated = document.stated();
    let [sketch_pick, unread] = picks(&extrude(&stated).profile) else {
        panic!("expected two picks")
    };
    assert_eq!(sketch_pick.target, PickTarget::Sketch(sketch));
    assert_eq!(
        *unread,
        crate::design_v11::read::named(PickTarget::Native { within: None }, 111u32)
    );
    assert!(stated.native("profile"));
}

/// A member that selects a design object beside a sketch-profile operand is
/// read as a source of the profile. An object that is not found is a native
/// pick.
#[test]
fn a_selected_object_beside_a_sketch_operand_is_named_as_an_assumption() {
    for found in [true, false] {
        let mut document = length(over_face(DISTANCE, UP, false), "AlongDistance", 8.0);
        let sketch = add_sketch(&mut document);
        document.records.design_construction_operand_groups =
            vec![group(0, 100, &[101, 131], DesignOperandRole::PROFILE)];
        let plane = work_plane(40);
        let target = if found {
            datum(&plane)
        } else {
            PickTarget::Native { within: None }
        };
        if found {
            document.records.design_parameter_scopes.push(plane);
        }
        let stated = document.entities([entity(131, 39, None)]).stated();
        let [sketch_pick, selected] = picks(&extrude(&stated).profile) else {
            panic!("expected two picks")
        };
        assert_eq!(sketch_pick.target, PickTarget::Sketch(sketch));
        assert_eq!(*selected, crate::design_v11::read::named(target, 131u32));
        assert_eq!(stated.native("profile"), !found);
        let assumed = F3dLossCode::FeatureExtrudeProfileMemberAssumed;
        assert_eq!(noted_with(&stated, assumed, "[131]"), found);
    }
}

/// Several sketch-profile operands and a face in a parent and a child group
/// are all sources of the profile.
#[test]
fn several_sketch_operands_and_a_face_in_two_profile_groups_are_all_named() {
    let mut document = length(over_face(DISTANCE, UP, false), "AlongDistance", 8.0);
    let extrude_scope = document.records.design_parameter_scopes[0]
        .extrude_mut()
        .unwrap();
    let first = extrude_scope.extrude_profile.take().unwrap();
    let mut second = first.clone();
    second.record_index = 102;
    extrude_scope.extrude_native_profiles = Some(vec![first, second]);
    document.records.design_construction_operand_groups = vec![
        group(0, 100, &[101, 102, 110], DesignOperandRole::PROFILE),
        group(1, 110, &[121], DesignOperandRole::PROFILE),
    ];
    let stated = document.stated();
    let profile = &extrude(&stated).profile;
    assert_eq!(names(profile), [101, 102, 121]);
    assert!(picks(profile)[2].witness.is_some());
}

fn charged(stated: &Stated, code: F3dLossCode) -> bool {
    stated.losses.iter().any(|loss| loss.code == code.kind())
}

/// A reading that the records do not settle is charged where it is made, also
/// where another operand is not read.
#[test]
fn an_unsettled_reading_of_an_extrusion_is_charged() {
    use DesignExtrudeExtent as Extent;
    let bodies = || group(1, 120, &[121], DesignOperandRole::ROLE_0X5);
    let held = |extent| document(to(extent)).groups([bodies()]).stated();
    let auxiliary = F3dLossCode::FeatureExtrudeAuxiliarySelectionNative;
    for extent in [
        Extent::OneSidedDistance,
        Extent::TwoSidedDistance,
        Extent::SymmetricDistance,
        Extent::TwoSidedDistanceThroughAll,
        Extent::TwoSidedThroughAllToFace,
    ] {
        assert!(charged(&held(extent), auxiliary), "{extent:?}");
        assert!(!charged(&document(to(extent)).stated(), auxiliary));
    }
    assert!(!charged(&held(Extent::OneSidedToFace), auxiliary));
    let option = F3dLossCode::FeatureExtrudeTargetOptionAssumed;
    for (extent, assumed) in [
        (Extent::TwoSidedTargetToDistanceOptionZero, true),
        (Extent::TwoSidedToTargetsOptionZero, true),
        (Extent::TwoSidedToTargetsOptionTwo, true),
        (Extent::TwoSidedToFaces, false),
    ] {
        let join = Form {
            operation: DesignExtrudeOperation::Join,
            ..to(extent)
        };
        assert_eq!(charged(&document(join).stated(), option), assumed);
    }
    let control = F3dLossCode::FeatureExtrudeFaceControlAssumed;
    let stated = |extent| document(to(extent)).stated();
    assert!(charged(
        &stated(Extent::TwoSidedDistanceToFaceControlOne),
        control
    ));
    assert!(!charged(&stated(Extent::TwoSidedDistanceToFace), control));
}

#[test]
fn a_surface_profile_of_edges_is_charged() {
    let code = F3dLossCode::FeatureExtrudeSurfaceProfileAssumed;
    let edges = group(0, 100, &[101], DesignOperandRole::ROLE_0X43);
    let document = Document::new([extrusion(stored(DISTANCE))]).groups([edges]);
    let stated = length(document, "AlongDistance", 8.0).stated();
    assert!(charged(&stated, code));
    assert_eq!(names(&extrude(&stated).profile), [101]);
    assert!(!charged(&document_with_distance().stated(), code));
}

fn document_with_distance() -> Document {
    length(document(DISTANCE), "AlongDistance", 8.0)
}

#[test]
fn a_symmetric_distance_without_a_measurement_word_stays_unstated() {
    let reading = |stated: &Stated| {
        let code = F3dLossCode::FeatureExtrudeSymmetricMeasureUnstated.kind();
        let mut notes = stated.losses.iter().filter(|loss| loss.code == code);
        notes.next().map(|loss| loss.message.clone())
    };
    let form = to(DesignExtrudeExtent::SymmetricDistance);
    let whole = length(document(form), "AlongDistance", 8.0).stated();
    assert!(reading(&whole).unwrap().contains("measure unstated"));
    assert_eq!(
        extrude(&whole).span,
        Some(Span::Symmetric {
            amount: Some(parameter(0)),
            measure: None,
            limit: None,
        })
    );
    let mut fixed = stored(form);
    fixed.fixed_extrude_parameters = Some(
        json::from_value(cadmpeg_core::json!({
            "along_distance": {
                "carrier": "fixed_scalar",
                "scalar": { "value": 0.8, "record_index": 20, "value_offset": 2 }
            }
        }))
        .unwrap(),
    );
    let each = with(extrusion(fixed)).stated();
    assert!(reading(&each).unwrap().contains("measure unstated"));
    assert_eq!(
        extrude(&each).span,
        Some(Span::Symmetric {
            amount: Some(Dimension::Literal(Length::new(8.0).unwrap())),
            measure: None,
            limit: None,
        })
    );
    let mut lanes = stored(form);
    if let Some(DesignExtrudePrologue::ReferenceAware {
        side_extent_discriminators,
        ..
    }) = &mut lanes.extrude_prologue
    {
        *side_extent_discriminators = [1, 1];
    }
    let lanes = length(with(extrusion(lanes)), "AlongDistance", 8.0).stated();
    assert!(reading(&lanes).unwrap().contains("measure unstated"));
    assert_eq!(
        extrude(&lanes).span,
        Some(Span::Symmetric {
            amount: Some(parameter(0)),
            measure: None,
            limit: None,
        })
    );
}

#[test]
fn a_symmetric_measurement_word_sets_the_measure() {
    use crate::records::feature::extrude::{DesignExtrudeDistanceTail, DesignExtrudeMeasurement};

    let span = |measurement, expect_unstated| {
        let mut record = stored(to(DesignExtrudeExtent::SymmetricDistance));
        let Some(DesignExtrudePrologue::ReferenceAware { distance_tail, .. }) =
            record.extrude_prologue.as_mut()
        else {
            panic!("reference-aware prologue");
        };
        *distance_tail = Some(DesignExtrudeDistanceTail {
            target_option: 1,
            target_option_offset: 0,
            measurement,
            measurement_offset: 0,
        });
        let stated = length(with(extrusion(record)), "AlongDistance", 8.0).stated();
        if expect_unstated {
            assert!(reading_of(&stated).is_some());
        } else {
            assert!(stated.complete());
            assert!(reading_of(&stated).is_none());
        }
        extrude(&stated).span.clone()
    };
    let amount = Some(parameter(0));
    assert_eq!(
        span(DesignExtrudeMeasurement::EachSide, false),
        Some(Span::Symmetric {
            amount: amount.clone(),
            measure: Some(SymmetricMeasure::PerSide),
            limit: None,
        })
    );
    assert_eq!(
        span(DesignExtrudeMeasurement::WholeTravel, false),
        Some(Span::Symmetric {
            amount: amount.clone(),
            measure: Some(SymmetricMeasure::Total),
            limit: None,
        })
    );
    assert_eq!(
        span(DesignExtrudeMeasurement::Sided, true),
        Some(Span::Symmetric {
            amount,
            measure: None,
            limit: None,
        })
    );
}

fn reading_of(stated: &Stated) -> Option<String> {
    let code = F3dLossCode::FeatureExtrudeSymmetricMeasureUnstated.kind();
    stated
        .losses
        .iter()
        .find(|loss| loss.code == code)
        .map(|loss| loss.message.clone())
}

#[test]
fn a_start_that_the_records_do_not_settle_is_charged() {
    let absent = F3dLossCode::FeatureExtrudeStartFaceAbsentAssumed;
    let form = |start| Form {
        start,
        ..to(DesignExtrudeExtent::OneSidedToFace)
    };
    for (start, assumed) in [
        (DesignExtrudeStart::FromFace, true),
        (DesignExtrudeStart::OffsetProfilePlane, false),
    ] {
        let document = document(form(start)).groups([end(1, 120, 121)]);
        let stated = length(document, "ProfileOffset", 2.0).stated();
        assert_eq!(charged(&stated, absent), assumed);
    }
    let direction = F3dLossCode::FeatureExtrudeStartOffsetDirectionAssumed;
    let form = Form {
        start: DesignExtrudeStart::FromFace,
        ..DISTANCE
    };
    let inclined = Vector3::new(0.8, 0.0, 0.6);
    for (normal, offset, assumed) in [
        (UP, 2.0, false),
        (inclined, 2.0, false),
        (Vector3::new(1.0, 0.0, 0.0), 2.0, true),
        (Vector3::new(1.0, 0.0, 0.0), 0.0, false),
    ] {
        let start = faces(1, 120, 121, DesignExtrudeFaceRole::Start);
        let document = over_face(form, normal, false).groups([start]);
        let document = length(document, "ProfileOffset", offset);
        let stated = length(document, "AlongDistance", 8.0).stated();
        assert_eq!(charged(&stated, direction), assumed);
    }
    let cut = Form {
        operation: DesignExtrudeOperation::Cut,
        ..form
    };
    // A new body whose one group is its profile has no start group.
    for (form, offset) in [(form, true), (cut, false)] {
        let document = length(document(form), "ProfileOffset", 2.0);
        let stated = length(document, "AlongDistance", 8.0).stated();
        assert_eq!(
            extrude(&stated).origin == Some(ExtrudeOrigin::Offset(parameter(0))),
            offset
        );
        assert_eq!(charged(&stated, absent), offset);
        assert_eq!(stated.lost("the start faces"), !offset);
        assert_eq!(charged(&stated, direction), !offset);
    }
}

#[test]
fn a_taper_of_a_first_side_of_no_length_is_charged() {
    let code = F3dLossCode::FeatureExtrudeZeroSideTaperIgnored;
    for (distance, taper, ignored) in [(0.0, 0.1, true), (0.0, 0.0, false), (3.0, 0.1, false)] {
        let document = document(to(DesignExtrudeExtent::TwoSidedDistance));
        let document = length(document, "AlongDistance", distance);
        let document = length(document, "AgainstDistance", 2.0);
        let stated = angle(document, "TaperAngle", taper).stated();
        assert_eq!(charged(&stated, code), ignored);
    }
}

#[test]
fn an_opaque_word_of_a_distance_is_charged() {
    let mut stored = stored(DISTANCE);
    if let Some(DesignExtrudePrologue::ReferenceAware {
        opaque_distance_word,
        ..
    }) = &mut stored.extrude_prologue
    {
        *opaque_distance_word = Some(
            crate::records::feature::extrude::DesignExtrudeOpaqueDistanceWord {
                value: std::num::NonZeroU32::MIN,
                byte_offset: 7,
            },
        );
    }
    let stated = length(with(extrusion(stored)), "AlongDistance", 8.0).stated();
    assert!(charged(
        &stated,
        F3dLossCode::FeatureExtrudeOpaqueDistanceWordAssumed
    ));
}

/// An extrusion that acts on bodies it does not name.
#[test]
fn the_absent_bodies_of_a_boolean_are_charged() {
    let cut = Form {
        operation: DesignExtrudeOperation::Cut,
        ..DISTANCE
    };
    let stated = length(document(cut), "AlongDistance", 8.0).stated();
    assert!(!stated.marked && stated.lost("the target bodies"));
    let mut empty = length(document(cut), "AlongDistance", 8.0);
    empty.records.design_parameter_scopes[0].input_states = vec![state(4, Vec::new())];
    assert!(empty.stated().complete());
}

#[test]
fn a_through_all_cut_keeps_its_participant_subset() {
    participant_cut(&[141], &[141], true);
}

#[test]
fn a_through_all_cut_keeps_all_participants() {
    participant_cut(&[141, 142, 143], &[141, 142, 143], true);
}

#[test]
fn a_through_all_cut_assumes_unregistered_participants_are_whole_bodies() {
    participant_cut(&[141, 142], &[141, 142], false);
}

#[test]
fn a_through_all_cut_keeps_a_group_of_another_type_native() {
    let cut = Form {
        operation: DesignExtrudeOperation::Cut,
        extent: DesignExtrudeExtent::TwoSidedThroughAll,
        ..DISTANCE
    };
    let mut document = document(cut).groups([group(1, 140, &[141], DesignOperandRole::ROLE_0X5)]);
    let mut types = design_type_row(BODY_GUID, 1, "Geometry", &[141]);
    types.set_version(2);
    document.records.design_types = vec![types];
    let stated = document.stated();
    assert!(charged(
        &stated,
        F3dLossCode::FeatureExtrudeAuxiliarySelectionNative
    ));
    assert!(!charged(
        &stated,
        F3dLossCode::FeatureExtrudeParticipantBodyUnverified
    ));
}

fn participant_cut(members: &[u32], expected: &[i64], registered: bool) {
    let cut = Form {
        operation: DesignExtrudeOperation::Cut,
        extent: DesignExtrudeExtent::TwoSidedThroughAll,
        ..DISTANCE
    };
    let mut document = document(cut).groups([
        group(1, 140, members, DesignOperandRole::ROLE_0X5),
        group(2, 150, members, DesignOperandRole::ROLE_0X5),
    ]);
    if registered {
        document.records.design_types = vec![design_type_row(BODY_GUID, 1, "Geometry", members)];
    }
    let stated = document.stated();
    assert_eq!(
        charged(
            &stated,
            F3dLossCode::FeatureExtrudeParticipantBodyUnverified
        ),
        !registered
    );
    let Some(Boolean::Apply {
        op: BooleanOp::Cut,
        targets: Some(Targets::Selected(targets)),
    }) = &extrude(&stated).output.boolean
    else {
        panic!("expected selected cut targets")
    };
    assert_eq!(names(targets), expected);
    assert!(!stated.lost("the target bodies"));
    assert!(!charged(
        &stated,
        F3dLossCode::FeatureExtrudeAuxiliarySelectionNative
    ));
    assert_eq!(*limits(&stated).0, Limit::ThroughAll);
    assert_eq!(*limits(&stated).1, Limit::ThroughAll);
}

#[test]
fn a_through_all_cut_keeps_a_work_plane_group_native() {
    let form = Form {
        operation: DesignExtrudeOperation::Cut,
        ..to(DesignExtrudeExtent::TwoSidedThroughAll)
    };
    let document = Document::new([extrusion(stored(form)), work_plane(40)])
        .groups([
            group(0, 100, &[101], DesignOperandRole::PROFILE),
            group(1, 140, &[141], DesignOperandRole::ROLE_0X5),
        ])
        .entities([entity(141, 39, None)]);
    let stated = document.stated();
    assert_eq!(
        document.records.design_construction_operand_groups[1].members()[0].value,
        141
    );
    assert_eq!(document.records.design_entity_selection_operands.len(), 1);
    assert!(charged(
        &stated,
        F3dLossCode::FeatureExtrudeAuxiliarySelectionNative
    ));
    assert!(matches!(
        &extrude(&stated).output.boolean,
        Some(Boolean::Apply {
            targets: Some(Targets::Selected(Selection {
                picks: Picks::Unread,
                ..
            })),
            ..
        })
    ));
}

#[test]
fn non_cut_through_all_auxiliary_groups_are_charged() {
    for operation in [
        DesignExtrudeOperation::Join,
        DesignExtrudeOperation::Intersect,
        DesignExtrudeOperation::NewBody,
    ] {
        for extent in [
            DesignExtrudeExtent::OneSidedThroughAll,
            DesignExtrudeExtent::TwoSidedThroughAll,
            DesignExtrudeExtent::SymmetricThroughAll,
        ] {
            let stated = document(Form {
                operation,
                ..to(extent)
            })
            .groups([group(1, 140, &[141], DesignOperandRole::ROLE_0X5)])
            .stated();
            assert!(charged(
                &stated,
                F3dLossCode::FeatureExtrudeAuxiliarySelectionNative
            ));
        }
    }
}

#[test]
fn a_member_extrude_can_pick_a_synthesized_sketch_owner() {
    use crate::design_v11::{sketch, timeline};
    use cadmpeg_ir::design::container::{Container, OrderedKind, UnorderedKind};
    use cadmpeg_ir::design::feature::{Feature, FeatureDefinition};
    use cadmpeg_ir::design::ids::ContainerId;
    use cadmpeg_ir::design::ids::FeatureId;
    use cadmpeg_ir::design::refs::Member;

    let sketch_id = SketchId::mint("f3d:member.f3d@model:sketch#profile").unwrap();
    let mut model = crate::design::sketches::Sketches::default();
    model.planar.push(crate::design::sketches::Sketch {
        id: sketch_id.clone(),
        name: None,
        visible: None,
        frame: crate::design::sketches::SketchFrame::new(
            Point3::new(0.0, 0.0, 0.0),
            UP,
            Vector3 {
                x: 1.0,
                y: 0.0,
                z: 0.0,
            },
        )
        .unwrap(),
        origin: None,
        profiles: Vec::new(),
        native_ref: Some(
            "f3d:member.f3d@FusionAssetName[Active]/Design1/BulkStream.dat:sketch#20".to_owned(),
        ),
    });
    let owners = sketch::outside(&model, &[], &BTreeSet::default(), &BTreeSet::default())
        .into_values()
        .flatten()
        .collect::<Vec<_>>();
    assert_eq!(owners.len(), 1);
    assert!(owners[0]
        .id
        .as_str()
        .starts_with("f3d:member.f3d@design:sketch-owner#"));
    let mut operation = document(DISTANCE).stated().operation;
    let FeatureOperation::Extrude(extrude) = &mut operation else {
        panic!("extrude")
    };
    extrude.profile =
        crate::design_v11::selections::selection(vec![crate::design_v11::selections::picked(
            PickTarget::Sketch(sketch_id.clone()),
        )])
        .unwrap();
    let id = FeatureId::mint("f3d:member.f3d@model:feature#extrude").unwrap();
    let container = ContainerId::mint("f3d:member.f3d@design:container#timeline").unwrap();
    let mut projected = timeline::Projected::default();
    projected.features.push(Feature {
        id: id.clone(),
        name: None,
        suppressed: None,
        unstated: None,
        definition: FeatureDefinition {
            operation,
            assembly: None,
            refine: None,
            fuzzy_tolerance: None,
        },
        placement: None,
        component: None,
        driven_by: None,
        native_ref: None,
    });
    projected.containers.push(Container::Ordered {
        id: container.clone(),
        name: None,
        kind: OrderedKind::Timeline,
        members: vec![Member::Feature(id)],
        folders: Vec::new(),
        rollback: None,
        placement: None,
    });
    crate::test_support::with_decode_context(|ctx| {
        sketch::hold(
            ctx,
            "member.f3d@",
            owners.clone(),
            &[],
            (&HashMap::default(), &HashMap::default()),
            &mut projected,
            &mut Vec::new(),
        )
    })
    .unwrap();
    assert_eq!(projected.roots(), vec![container]);
    let mut ir = cadmpeg_ir::CadIr::empty();
    let definition = crate::tree::file_root_id();
    ir.model
        .product_definitions
        .push(cadmpeg_ir::products::ProductDefinition::new(
            definition.clone(),
            cadmpeg_ir::products::Storage::Embedded,
        ));
    ir.design.scopes.push(
        json::from_value(cadmpeg_core::json!({
            "definition": definition, "roots": projected.roots(),
            "active_arrangements": [], "occurrences": {}, "current": [], "unproduced": []
        }))
        .unwrap(),
    );
    ir.design.sketches.push(Sketch {
        loops: Vec::new(),
        id: sketch_id,
        owner: owners[0].id.clone(),
        name: None,
        plane: SketchPlane::Block,
        origin: None,
        solve: SketchSolve {
            state: None,
            status: EvaluationStatus::Current,
        },
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
        native_ref: None,
    });
    ir.design.features = projected.features;
    ir.design.containers = projected.containers;
    let mut detached = ir.clone();
    let Container::Ordered { members, .. } = &mut detached.design.containers[0] else {
        panic!("unexpected branch")
    };
    let owner = members.remove(0);
    let group = ContainerId::mint("f3d:member.f3d@design:container#sketches").unwrap();
    detached.design.containers.push(Container::Unordered {
        name: None,
        id: group.clone(),
        kind: UnorderedKind::Group,
        members: BTreeSet::from([owner]),
    });
    detached.design.scopes[0].roots.push(group);
    let report = cadmpeg_ir::validate::validate_neutral(&detached).unwrap();
    assert!(
        report.findings.iter().any(|finding| finding
            .message
            .contains("does not depend-order before its anchor")),
        "{:?}",
        report.findings
    );
    let report = cadmpeg_ir::validate::validate_neutral(&ir).unwrap();
    assert!(
        !report.findings.iter().any(|finding| finding
            .message
            .contains("does not depend-order before its anchor")),
        "{:?}",
        report.findings
    );
}

mod absent_limits;
mod cut_taper;
mod direction_to_target;
mod mixed_profile_walls;
mod opaque_walls;
mod opposed_normal;
mod other_component;
mod place_in_target;
mod plane_targets;
pub(in crate::design_v11) mod profile_place;
mod side_controls;
mod sketch_operands;
mod spatial_profile;
mod symmetric_measure;
mod tapered_through_all;
mod target_place;
mod turned_component;
