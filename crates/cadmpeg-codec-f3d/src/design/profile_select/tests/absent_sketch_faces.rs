// SPDX-License-Identifier: Apache-2.0

use crate::design::scope_histories::ScopeHistories;

use super::resolution_rules::{extrude_group, history_with_topologies, make_member};
use crate::design::geometry::ProfileGeometryWork;
use crate::design::profile_select::{
    bind_extrude_profile_selections, EntitySelectionPathResolution, ExtrudeBindInputs,
    ExtrudeProfileResolution, SketchCurveSelectionResolution,
};
use crate::design::profiles::{PlanarProfileRef, ProfileRef};
use crate::design::scope_members::Operands;
use cadmpeg_f3d_native::history_records::{
    AsmHistoricalCarrierBinding, AsmHistoricalPlane, AsmHistoricalRelation, AsmHistoricalTopology,
};
use cadmpeg_f3d_native::records::feature::scope::{
    DesignExtrudeScope, DesignParameterScope, DesignScopePayload,
};
use cadmpeg_f3d_native::records::topology::sketch_profile::{
    DesignSketchProfileOperand, DesignSketchProfileOperandDraft,
};
use cadmpeg_ir::math::{Point3, Vector3};

const FACE: i64 = 30;
/// The local identity of the member and the slot of the loop of the face.
const SHARED: i64 = 200;

fn one_face() -> AsmHistoricalTopology {
    AsmHistoricalTopology {
        faces: vec![FACE].into(),
        loops: vec![SHARED].into(),
        surfaces: vec![50].into(),
        face_loops: vec![AsmHistoricalRelation {
            owner_ref: FACE,
            member_refs: vec![SHARED],
        }]
        .into(),
        face_surfaces: vec![AsmHistoricalCarrierBinding {
            entity: FACE,
            carrier: 50,
        }]
        .into(),
        surface_planes: vec![AsmHistoricalPlane {
            surface: 50,
            origin: Point3::new(0.0, 0.0, 0.0),
            normal: Vector3::new(0.0, 0.0, 1.0),
        }]
        .into(),
        ..AsmHistoricalTopology::default()
    }
}

fn absent_sketch_operand() -> DesignSketchProfileOperand {
    DesignSketchProfileOperand::try_new(DesignSketchProfileOperandDraft {
        sketch_absent: true,
        text_record_index: None,
        selection_unread: false,
        scope_reference_ordinal: 0,
        record_index: 101,
        byte_offset: 300,
        class_tag: "308".to_owned().try_into().unwrap(),
        asset_id: "0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d"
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
    })
    .unwrap()
}

fn profile_with(operands: Option<Vec<DesignSketchProfileOperand>>) -> ProfileRef {
    let mut scope = DesignParameterScope::try_empty(
        "f3d:Design/BulkStream.dat:scope#7",
        DesignScopePayload::Extrude(Some(DesignExtrudeScope {
            extrude_native_profiles: operands,
            ..DesignExtrudeScope::default()
        })),
        7,
    )
    .unwrap();
    scope
        .try_edit(|draft| {
            draft.frame_length = 124;
            draft.paired_byte_offset = 124;
            draft.history_state_id = Some(1);
            draft.previous_history_state_id = Some(0);
            draft.previous_history_state_id_offset = Some(78);
        })
        .unwrap();
    let native = ProfileRef::Planar(PlanarProfileRef::Native(scope.id.clone()));
    let mut extrusion = crate::test_support::extrusion::new_body(&scope, native);
    let group = extrude_group(vec![21]);
    let members = [make_member(group.record_index, 0, 21, None)];
    let groups = [group];
    let histories = [history_with_topologies(&[one_face(), one_face()])];
    let work = ProfileGeometryWork::new();
    crate::test_support::with_decode_context(|ctx| {
        bind_extrude_profile_selections(
            std::slice::from_mut(&mut extrusion),
            &ExtrudeBindInputs {
                groups: &groups,
                members: &members,
                sketches: &[],
                curve_resolution: &SketchCurveSelectionResolution {
                    groups: &crate::design::scope_members::ScopeGroups::of(&[]),
                    paths: EntitySelectionPathResolution {
                        operands: Operands::held(&[]),
                        profile_curves: &[],
                        placements: &[],
                        curve_identities: &[],
                        sketches: &[],
                        sketch_entities: &[],
                        spatial_sketches: &[],
                        spatial_sketch_entities: &[],
                    },
                },
                resolution: ExtrudeProfileResolution {
                    entities: &[],
                    spatial_sketches: &[],
                    spatial_entities: &[],
                    histories: &histories,
                    scope_histories: &ScopeHistories::default(),
                    linear_tolerance: 1.0e-6,
                    angular_tolerance: 1.0e-9,
                    profile_work: &work,
                    ctx,
                },
            },
            &cadmpeg_f3d_native::history_records::state_index::StateRowsStore::default(),
        )
    })
    .unwrap();
    extrusion.profile
}

#[test]
fn a_member_that_selects_curves_of_an_absent_sketch_names_no_face() {
    let ProfileRef::Planar(PlanarProfileRef::HistoricalFaces { slots, .. }) = profile_with(None)
    else {
        panic!("the face that the local identity names")
    };
    assert_eq!(slots.as_slice(), [FACE]);
    assert!(matches!(
        profile_with(Some(vec![absent_sketch_operand()])),
        ProfileRef::Planar(PlanarProfileRef::Native(_))
    ));
}
