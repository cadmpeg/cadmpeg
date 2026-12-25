// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::design::decode::operands::work_constructions::TRACKED_ENTITY_IDENTITY_TYPE_GUID;
use crate::records::entity_header::SegmentType;
use crate::records::feature::scope::DesignSplitScope;
use crate::records::sketch_geometry::SketchCurveIdentity;
use crate::test_support::origin_types::{component_row, origin_design_types};
use cadmpeg_ir::design::container::{Container, OrderedKind};
use cadmpeg_ir::design::ids::{ContainerId, SketchEntityId, SketchId};
use cadmpeg_ir::design::ops::sketch::{EntityDefinition, Planar, PlanarCurve, SketchEntity};
use cadmpeg_ir::design::refs::Member;
use cadmpeg_ir::design::selection::PrincipalEntity;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::units::{FinitePoint2, FinitePoint3};

fn compact_entity(record: u32, primary_identity: u64) -> DesignEntitySelectionOperand {
    DesignEntitySelectionOperand::try_new(DesignEntitySelectionOperandDraft {
        id: format!("{STREAM}:entity#{record}"),
        scope_record_index: SCOPE,
        group_record_index: 100,
        group_member_ordinal: 0,
        record_index: record,
        byte_offset: 0,
        class_tag: "267".to_owned().try_into().unwrap(),
        asset_id: "0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d"
            .to_owned()
            .try_into()
            .unwrap(),
        asset_id_offset: 32,
        context_id: "1b2c3d4e-5f6a-4b7c-8d9e-0f1a2b3c4d5e"
            .to_owned()
            .try_into()
            .unwrap(),
        context_id_offset: 108,
        serialization_form: SelectionSerializationForm::Zero,
        identity_record_index: record + 2,
        identity_record_offset: 200,
        primary_identity,
        primary_identity_offset: 221,
        secondary: None,
        historical_edge_candidates: Vec::new(),
        historical_face_candidates: Vec::new(),
        resolved_edge_slot: None,
        next_record_index: record + 3,
        next_byte_offset: 229,
    })
    .unwrap()
}

fn sketch_scope(record: u32) -> DesignParameterScope {
    let mut s = scope(DesignFeatureKind::Sketch);
    s.record_index = record;
    s.id = format!("{STREAM}:design-parameter-scope#{record}");
    s
}

/// The line with the persistent identity `primary_id` of the sketch `owner`:
/// its native record and its entity.
pub(super) fn sketch_line(
    owner: u32,
    primary_id: u64,
    suffix: &str,
) -> (SketchCurveIdentity, SketchEntity<Planar>) {
    let native_id = format!("{STREAM}:sketch-curve#{suffix}");
    let identity = SketchCurveIdentity {
        id: native_id.clone(),
        record_index: 700,
        owner_reference: Some(owner),
        geometry_group: None,
        class_tag: "348".to_owned().try_into().unwrap(),
        byte_offset: 0,
        geometry_offset: 0,
        entity_genesis: None,
        primary_id: primary_id.try_into().unwrap(),
        secondary_id: 0,
        geometry: None,
        planar_z_noise: None,
        tail_marker: None,
        construction: None,
        fixed: None,
    };
    let entity = SketchEntity {
        id: SketchEntityId::mint(format!("synthetic:test:sketch-entity#{suffix}")).unwrap(),
        sketch: SketchId::mint("synthetic:test:sketch#tool").unwrap(),
        definition: EntityDefinition::Free(PlanarCurve::Line {
            start: FinitePoint2::new(Point2::new(0.0, 0.0)).unwrap(),
            end: FinitePoint2::new(Point2::new(5.0, 0.0)).unwrap(),
        }),
        roles: Vec::new(),
        construction: None,
        centerline: None,
        native: None,
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
        native_ref: cadmpeg_ir::native::native_record_id(&native_id),
    };
    (identity, entity)
}

fn curve_doc(sketch_first: bool, duplicate_record: bool) -> Document {
    let sketch = sketch_scope(600);
    let split = split_scope(false);
    let split_id = crate::record_ids::neutral_feature_id(&split);
    let sketch_id = crate::record_ids::neutral_feature_id(&sketch);
    let members = if sketch_first {
        vec![Member::Feature(sketch_id), Member::Feature(split_id)]
    } else {
        vec![Member::Feature(split_id), Member::Feature(sketch_id)]
    };
    let mut doc = Document::new([split, sketch])
        .groups([
            group(0, 100, &[101], DesignOperandRole::ROLE_0X21),
            group(2, 102, &[103], DesignOperandRole::BODIES_A),
        ])
        .entities([compact_entity(101, 700)]);
    doc.ir.design.containers = vec![Container::Ordered {
        id: ContainerId::mint("synthetic:test:container#1").unwrap(),
        name: None,
        kind: OrderedKind::Timeline,
        members,
        folders: Vec::new(),
        rollback: None,
        placement: None,
    }];
    let (c1, e1) = sketch_line(600, 10, "a");
    doc.records.sketch_curve_identities.push(c1);
    doc.sketches.entities.push(e1);
    if duplicate_record {
        let (c2, e2) = sketch_line(600, 11, "b");
        doc.records.sketch_curve_identities.push(c2);
        doc.sketches.entities.push(e2);
    }
    doc
}

#[test]
fn compact_three_record_split_resolves_preceding_sketch_curve() {
    let stated = curve_doc(true, false).stated();
    assert!(!stated.noted(F3dLossCode::FeatureSplitToolFaceUnresolved));
    assert!(stated.noted(F3dLossCode::FeatureSplitSketchNormalAssumed));
    let FeatureOperation::Split(split) = stated.operation else {
        panic!("expected split");
    };
    let SplitMode::ByTools {
        tools: SplitTool::Geometry { tools, .. },
        method,
        ..
    } = split.mode
    else {
        panic!("expected geometry split");
    };
    assert_eq!(picks(&tools).len(), 1);
    assert!(matches!(
        picks(&tools)[0].target,
        PickTarget::SketchEntity(_)
    ));
    assert_eq!(
        method,
        Some(SplitMethod::Project(Box::new(
            ProjectionDirection::SketchNormal
        )))
    );
}

fn split_payload(scope: &mut DesignParameterScope) -> &mut DesignSplitScope {
    let DesignScopePayloadMut::Split(split) = scope.payload_mut() else {
        panic!("split scope")
    };
    split
}

/// `document`, whose first scope follows a state with the edge 31.
fn after_edge(mut document: Document, interior: FinitePoint3) -> Document {
    let scope = &mut document.records.design_parameter_scopes[0];
    // The extension of the fixture has no place in the frame, which an edit
    // checks.
    let extension = split_payload(scope).extend_tool.take();
    scope
        .try_edit(|draft| {
            draft.previous_history_state_id = Some(4);
            draft.layout_fixture_tail();
        })
        .unwrap();
    split_payload(scope).extend_tool = extension;
    scope.input_states = vec![state(4, vec![edge_at(31, interior)])];
    document
}

#[test]
fn a_number_of_a_curve_and_an_edge_is_read_as_the_curve_under_a_loss() {
    let interior = FinitePoint3::new(cadmpeg_ir::math::Point3::new(60.0, 20.0, 2.0)).unwrap();
    // The state holds the edge 31 and no edge 32.
    for (edge, witness) in [(None, None), (Some(32), None), (Some(31), Some(interior))] {
        let mut document = after_edge(curve_doc(true, false), interior);
        document.records.design_entity_selection_operands[0].resolved_edge_slot = edge;
        let stated = document.stated();
        assert_eq!(
            stated.noted(F3dLossCode::FeatureSelectionSketchOrBodyAssumed),
            witness.is_some()
        );
        let FeatureOperation::Split(split) = stated.operation else {
            panic!("expected split");
        };
        let SplitMode::ByTools {
            tools: SplitTool::Geometry { tools, .. },
            ..
        } = split.mode
        else {
            panic!("expected geometry split");
        };
        let [pick] = picks(&tools) else {
            panic!("expected one tool")
        };
        assert!(matches!(pick.target, PickTarget::SketchEntity(_)));
        assert_eq!(
            pick.witness.as_ref().and_then(|witness| witness.point),
            witness
        );
    }
}

/// The type rows that register the identity record of the first selection of
/// `document` as a tracked entity identity of each of `versions`.
fn identity_types(document: &Document, versions: &[u32]) -> Vec<SegmentType> {
    let identity = document.records.design_entity_selection_operands[0].identity_record_index();
    versions
        .iter()
        .map(|version| {
            crate::test_support::design_type_row(
                TRACKED_ENTITY_IDENTITY_TYPE_GUID,
                *version,
                "Fusion",
                &[identity],
            )
        })
        .collect()
}

#[test]
fn a_tracked_identity_number_names_the_design_object_alone() {
    let interior = FinitePoint3::new(cadmpeg_ir::math::Point3::new(60.0, 20.0, 2.0)).unwrap();
    // Another version, or two registrations, leave the number open.
    for (versions, tracked) in [(&[0][..], true), (&[1], false), (&[0, 0], false)] {
        for mut document in [
            after_edge(curve_doc(true, false), interior),
            after_edge(origin_plane_doc(), interior),
        ] {
            document.records.design_entity_selection_operands[0].resolved_edge_slot = Some(31);
            let types = identity_types(&document, versions);
            document.records.design_types.extend(types);
            let stated = document.stated();
            assert_eq!(
                stated.noted(F3dLossCode::FeatureSelectionSketchOrBodyAssumed),
                !tracked,
                "{versions:?}"
            );
            let FeatureOperation::Split(split) = stated.operation else {
                panic!("expected split");
            };
            let SplitMode::ByTools { tools, .. } = &split.mode else {
                panic!("expected a split by tools");
            };
            let [pick] = (match tools {
                SplitTool::Geometry { tools, .. } => picks(tools),
                SplitTool::Plane(tool) => picks(reference(&tool.inputs[0])),
                SplitTool::Silhouette(_) => panic!("expected a curve or a plane tool"),
            }) else {
                panic!("expected one tool")
            };
            let curve = matches!(pick.target, PickTarget::SketchEntity(_));
            assert!(curve || matches!(pick.target, PickTarget::Principal { .. }));
            assert_eq!(pick.witness.is_some(), curve && !tracked, "{versions:?}");
        }
    }
}

#[test]
fn a_plane_carries_no_witness_of_an_edge_with_an_equal_number() {
    let interior = FinitePoint3::new(cadmpeg_ir::math::Point3::new(60.0, 20.0, 2.0)).unwrap();
    let plane = work_plane(601);
    let datum = datum(&plane);
    let by_datum = Document::new([split_scope(false), plane])
        .groups([
            group(0, 100, &[101], DesignOperandRole::ROLE_0X21),
            group(2, 102, &[103], DesignOperandRole::BODIES_A),
        ])
        .entities([entity(101, 600, None)]);
    let by_compact_datum = Document::new([split_scope(false), work_plane(601)])
        .groups([
            group(0, 100, &[101], DesignOperandRole::ROLE_0X21),
            group(2, 102, &[103], DesignOperandRole::BODIES_A),
        ])
        .entities([compact_entity(101, 600)]);
    let by_origin_plane = origin_plane_doc();
    let principal = PickTarget::Principal {
        entity: PrincipalEntity::YzPlane,
        container: None,
    };
    for (mut document, target) in [
        (by_datum, datum.clone()),
        (by_compact_datum, datum),
        (by_origin_plane, principal),
    ] {
        document.records.design_entity_selection_operands[0].resolved_edge_slot = Some(31);
        let stated = after_edge(document, interior).stated();
        assert!(stated.noted(F3dLossCode::FeatureSelectionSketchOrBodyAssumed));
        let FeatureOperation::Split(split) = stated.operation else {
            panic!("expected split");
        };
        let SplitMode::ByTools {
            tools: SplitTool::Plane(tool),
            ..
        } = &split.mode
        else {
            panic!("expected plane tool");
        };
        let [pick] = picks(reference(&tool.inputs[0])) else {
            panic!("expected one tool")
        };
        assert_eq!((&pick.target, &pick.witness), (&target, &None));
    }
}

#[test]
fn compact_three_record_split_rejects_forward_or_ambiguous_sketch_curve() {
    for (sketch_first, duplicate) in [(false, false), (true, true)] {
        let stated = curve_doc(sketch_first, duplicate).stated();
        assert!(stated.noted(F3dLossCode::FeatureSplitToolFaceUnresolved));
        assert!(!stated.noted(F3dLossCode::FeatureSplitSketchNormalAssumed));
    }
}

/// A Split of a body by the YZ origin plane.
fn origin_plane_doc() -> Document {
    let mut doc = Document::new([split_scope(false)])
        .groups([
            group(0, 100, &[101], DesignOperandRole::ROLE_0X21),
            group(2, 102, &[103], DesignOperandRole::BODIES_A),
        ])
        .entities([compact_entity(101, 42)]);
    doc.records.design_types = origin_design_types("f3d:Design/MetaStream.dat", 37);
    doc.records
        .design_types
        .push(component_row("f3d:Design/MetaStream.dat", [1]));
    doc
}

#[test]
fn compact_three_record_split_resolves_origin_plane() {
    let stated = origin_plane_doc().stated();
    assert!(!stated.noted(F3dLossCode::FeatureSplitToolFaceUnresolved));
    let FeatureOperation::Split(split) = stated.operation else {
        panic!("expected split");
    };
    let SplitMode::ByTools {
        tools: SplitTool::Plane(tool),
        ..
    } = &split.mode
    else {
        panic!("expected plane tool");
    };
    assert_eq!(
        picks(reference(&tool.inputs[0]))[0].target,
        PickTarget::Principal {
            entity: PrincipalEntity::YzPlane,
            container: None,
        }
    );
}
