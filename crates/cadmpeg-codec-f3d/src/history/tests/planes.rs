// SPDX-License-Identifier: Apache-2.0

use crate::design::scope_histories::HistoryDraft;
use crate::history::selection::{
    finish_mirror_selection_planes, historical_loop_plane, historical_mirror_plane,
    prepare_mirror_selection_planes, visit_mirror_face_plane_job, MirrorFacePlaneOutcome,
    MirrorSelectionInputs,
};

fn bind_mirror_selection_planes(
    scopes: &mut [cadmpeg_f3d_native::records::feature::scope::DesignParameterScope],
    inputs: &MirrorSelectionInputs<'_>,
) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    let (plan, jobs) = prepare_mirror_selection_planes(scopes, inputs);
    let batches = crate::history::binding_histories::visit_histories_with_topology(
        inputs.histories,
        jobs,
        true,
        |all, h, _s, topology, group, out: &mut Vec<MirrorFacePlaneOutcome>| {
            for job in group {
                out.push(visit_mirror_face_plane_job(&all[h], topology, &job));
            }
        },
    );
    finish_mirror_selection_planes(
        plan,
        batches.into_iter().flatten(),
        scopes,
        inputs.operands,
        inputs.identities,
        (inputs.histories, inputs.scope_histories),
    )
}
use cadmpeg_core::serde_erase::json;
use cadmpeg_f3d_native::history_records::{
    AsmDeltaState, AsmHistoricalCarrierBinding, AsmHistoricalTopology, AsmHistory,
};
use cadmpeg_f3d_native::records::topology::body_recipe::AsmHistoricalEntityKind;

#[test]
fn mirror_plane_binding_falls_back_when_identity_has_no_persistent_value() {
    use cadmpeg_f3d_native::history_records::AsmHistoricalPlane;
    use cadmpeg_ir::math::{Point3, Vector3};
    let mut scope = cadmpeg_f3d_native::records::feature::scope::DesignParameterScope::try_empty(
        "f3d:Design/BulkStream.dat:scope#42",
        cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::Mirror,
        42,
    )
    .unwrap();
    scope
        .try_edit(|draft| {
            draft.history_state_id = Some(2);
            draft.previous_history_state_id = Some(1);
            draft.layout_fixture_tail();
        })
        .unwrap();
    if let cadmpeg_f3d_native::records::feature::scope::DesignScopePayloadMut::Mirror(slot) =
        scope.payload_mut()
    {
        *slot = Some(
            json::from_value(cadmpeg_core::json!({
                "count": 2, "count_record_index": 11, "count_offset": 0,
                "stitch_tolerance": 0.001, "stitch_tolerance_record_index": 12,
                "stitch_tolerance_offset": 0, "seed_group_record_index": 20,
                "plane_group_record_index": 30, "plane_selection_record_index": 40
            }))
            .expect("mirror construction"),
        );
    }
    let group: cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup =
        json::from_value(cadmpeg_core::json!({
            "id": "f3d:Design/BulkStream.dat:group#30", "scope_record_index": 42,
            "scope_reference_ordinal": 0, "record_index": 30, "byte_offset": 0,
            "class_tag": "282", "members": [40], "member_offsets": [0],
            "frame": {"member_count_offset": 0, "opaque_index": 1,
                "opaque_index_offset": 18, "opaque_scalar": 0.0,
                "opaque_scalar_offset": 22, "variant": false},
            "role": 21_474_836_480u64, "role_offset": 0,
            "paired_class_tag": "261", "paired_byte_offset": 0
        }))
        .expect("mirror plane group");
    let mut operand: cadmpeg_f3d_native::records::topology::entity_selection::DesignEntitySelectionOperand =
        json::from_value(cadmpeg_core::json!({
            "id": "f3d:Design/BulkStream.dat:operand#40", "scope_record_index": 42,
            "group_record_index": 30, "group_member_ordinal": 0, "record_index": 40,
            "byte_offset": 0, "class_tag": "313", "asset_id": "0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d",
            "asset_id_offset": 0, "context_id": "1b2c3d4e-5f6a-4b7c-8d9e-0f1a2b3c4d5e", "context_id_offset": 0,
            "identity_record_index": 43, "identity_record_offset": 0,
            "primary_identity": 10, "primary_identity_offset": 21,
            "next_record_index": 42, "next_byte_offset": 29
        }))
        .expect("mirror plane selection");
    let state = |state_id, topology, next_ref| {
        (
            cadmpeg_f3d_native::history_records::AsmDeltaState {
                id: format!("history:state#{state_id}"),
                parent: "history".into(),
                byte_offset: 0,
                state_id,
                version_flag: 1,
                state_flag: 0,
                previous_ref: None,
                next_ref,
                node_index: state_id,
                partner_ref: None,
                owner_ref: 0,
                bulletin_boards: Vec::new(),
                records: Vec::new(),
                transition: None,
            },
            Some(topology),
            Vec::new(),
        )
    };
    let history = crate::test_support::history::history(
        "history".into(),
        0,
        None,
        false,
        vec![
            state(
                2,
                cadmpeg_f3d_native::history_records::AsmHistoricalTopology::default(),
                Some(1),
            ),
            state(
                1,
                cadmpeg_f3d_native::history_records::AsmHistoricalTopology {
                    faces: vec![10].into(),
                    face_surfaces: vec![
                        cadmpeg_f3d_native::history_records::AsmHistoricalCarrierBinding {
                            entity: 10,
                            carrier: 20,
                        },
                    ]
                    .into(),
                    surface_planes: vec![AsmHistoricalPlane {
                        surface: 20,
                        origin: Point3::new(1.0, 2.0, 3.0),
                        normal: Vector3::new(0.0, 0.0, 1.0),
                    }]
                    .into(),
                    ..Default::default()
                },
                None,
            ),
        ],
    );

    {
        let types =
            crate::test_support::origin_types::origin_design_types("f3d:Design/MetaStream.dat", 39);
        bind_mirror_selection_planes(
            std::slice::from_mut(&mut scope),
            &crate::history::selection::MirrorSelectionInputs {
                groups: std::slice::from_ref(&group),
                operands: std::slice::from_ref(&operand),
                face_operands: &[],
                identities: &[],
                histories: std::slice::from_ref(&history),
                scope_histories: &HistoryDraft::default(),
                design_types: &types,
            },
        );
    };

    let construction = scope.mirror_construction().expect("mirror construction");
    assert_eq!(
        construction.plane,
        cadmpeg_f3d_native::records::feature::patterns::DesignPlane::from_parts(
            cadmpeg_ir::scalar::FinitePoint3::new(Point3::new(1.0, 2.0, 3.0))
                .expect("finite plane origin"),
            cadmpeg_ir::scalar::FiniteVector3::new(Vector3::new(0.0, 0.0, 1.0))
                .expect("finite plane normal")
        )
    );

    operand.primary_identity = 44;
    {
        let types =
            crate::test_support::origin_types::origin_design_types("f3d:Design/MetaStream.dat", 39);
        bind_mirror_selection_planes(
            std::slice::from_mut(&mut scope),
            &crate::history::selection::MirrorSelectionInputs {
                groups: std::slice::from_ref(&group),
                operands: std::slice::from_ref(&operand),
                face_operands: &[],
                identities: &[],
                histories: std::slice::from_ref(&history),
                scope_histories: &HistoryDraft::default(),
                design_types: &types,
            },
        );
    };

    let construction = scope.mirror_construction().expect("mirror construction");
    assert_eq!(
        construction.plane,
        cadmpeg_f3d_native::records::feature::patterns::DesignPlane::from_parts(
            cadmpeg_ir::scalar::FinitePoint3::new(Point3::new(0.0, 0.0, 0.0))
                .expect("finite plane origin"),
            cadmpeg_ir::scalar::FiniteVector3::new(Vector3::new(1.0, 0.0, 0.0))
                .expect("finite plane normal")
        )
    );
}

#[test]
fn historical_loop_plane_requires_coincident_axis_bearing_curves() {
    use cadmpeg_f3d_native::history_records::{
        AsmHistoricalCoedge, AsmHistoricalCurveAxis, AsmHistoricalOptionalCarrierBinding,
        AsmHistoricalRelation, AsmHistoricalTopology,
    };
    use cadmpeg_ir::math::{Point3, Vector3};

    let mut topology = AsmHistoricalTopology {
        loop_coedges: vec![AsmHistoricalRelation {
            owner_ref: 5,
            member_refs: vec![6, 7],
        }]
        .into(),
        coedge_topology: vec![
            AsmHistoricalCoedge {
                coedge: 6,
                owner_loop: 5,
                edge: 10,
                next: 7,
                previous: 7,
                radial_next: 6,
            },
            AsmHistoricalCoedge {
                coedge: 7,
                owner_loop: 5,
                edge: 11,
                next: 6,
                previous: 6,
                radial_next: 7,
            },
        ]
        .into(),
        edge_curves: vec![
            AsmHistoricalOptionalCarrierBinding {
                entity: 10,
                carrier: Some(20),
            },
            AsmHistoricalOptionalCarrierBinding {
                entity: 11,
                carrier: Some(21),
            },
        ]
        .into(),
        curve_axes: vec![
            AsmHistoricalCurveAxis {
                curve: 20,
                origin: Point3::new(1.0, 2.0, 3.0),
                direction: Vector3::new(0.0, 0.0, 1.0),
            },
            AsmHistoricalCurveAxis {
                curve: 21,
                origin: Point3::new(4.0, 5.0, 3.0),
                direction: Vector3::new(0.0, 0.0, -1.0),
            },
        ]
        .into(),
        ..Default::default()
    };
    let plane = historical_loop_plane(5, &topology).expect("coincident loop curve planes");
    assert_eq!(plane.origin, Point3::new(1.0, 2.0, 3.0));
    assert_eq!(plane.normal, Vector3::new(0.0, 0.0, 1.0));

    topology.curve_axes[1].origin.z = 4.0;
    assert!(historical_loop_plane(5, &topology).is_none());
}

#[test]
fn historical_mirror_plane_requires_one_exact_plane_in_the_selected_state() {
    use cadmpeg_f3d_native::history_records::AsmHistoricalPlane;
    use cadmpeg_ir::math::{Point3, Vector3};

    let topology = || AsmHistoricalTopology {
        faces: vec![27].into(),
        face_surfaces: vec![AsmHistoricalCarrierBinding {
            entity: 27,
            carrier: 41,
        }]
        .into(),
        surface_planes: vec![AsmHistoricalPlane {
            surface: 41,
            origin: Point3 {
                x: 1.0,
                y: 2.0,
                z: 3.0,
            },
            normal: Vector3 {
                x: 0.0,
                y: 0.0,
                z: 1.0,
            },
        }]
        .into(),
        ..AsmHistoricalTopology::default()
    };
    let state = |state_id, topology| {
        (
            AsmDeltaState {
                id: format!("history:state#{state_id}"),
                parent: "history".into(),
                byte_offset: 0,
                state_id,
                version_flag: 1,
                state_flag: 0,
                previous_ref: None,
                next_ref: None,
                node_index: state_id,
                partner_ref: None,
                owner_ref: 0,
                bulletin_boards: Vec::new(),
                records: Vec::new(),
                transition: None,
            },
            Some(topology),
            Vec::new(),
        )
    };
    let candidate =
        cadmpeg_f3d_native::records::topology::entity_selection::DesignEntitySelectionFaceCandidate {
            history_id: "history".into(),
            historical: cadmpeg_f3d_native::records::topology::fillet::HistoricalBinding {
                kind: AsmHistoricalEntityKind::Face,
                entity_ref: 69,
                state_ids: vec![2, 1],
            },
            face_slot: 27,
        };
    let mut history = crate::test_support::history::history(
        "history".into(),
        0,
        None,
        false,
        vec![state(2, topology()), state(1, topology())],
    );

    let plane = historical_mirror_plane(&candidate, 1, std::slice::from_ref(&history))
        .expect("stable selected-face plane");
    assert_eq!(
        plane.origin,
        Point3 {
            x: 1.0,
            y: 2.0,
            z: 3.0
        }
    );
    assert!(historical_mirror_plane(&candidate, 3, std::slice::from_ref(&history)).is_some());
    crate::test_support::history::edit(&mut history, 0, |topology, _| {
        topology.surface_planes[0].normal.z = -1.0;
    });
    assert!(historical_mirror_plane(&candidate, 1, std::slice::from_ref(&history)).is_some());
    assert!(historical_mirror_plane(&candidate, 3, std::slice::from_ref(&history)).is_some());
    crate::test_support::history::edit(&mut history, 0, |topology, _| {
        topology.surface_planes[0].origin.z = 4.0;
    });
    assert!(historical_mirror_plane(&candidate, 3, std::slice::from_ref(&history)).is_none());
    let duplicate = history
        .topology(&history.states()[1])
        .unwrap()
        .face_surfaces[0]
        .clone();
    history.states_mut()[1]
        .transition
        .as_mut()
        .unwrap()
        .rows
        .face_surfaces
        .set
        .push(duplicate);
    assert_eq!(
        history.check_transitions(),
        Err(cadmpeg_f3d_native::history_records::AsmTransitionError::UnsortedFamily)
    );
    assert!(historical_mirror_plane(&candidate, 1, &[history]).is_none());
}

fn bound_mirror_plane(
    primary_identity: u64,
    persistent_identity: Option<u64>,
    face: i64,
) -> Option<cadmpeg_f3d_native::records::feature::patterns::DesignPlane> {
    bound_mirror_plane_with(
        primary_identity,
        persistent_identity,
        face,
        &crate::test_support::origin_types::origin_design_types("f3d:Design/MetaStream.dat", 39),
    )
}

fn bound_mirror_plane_with(
    primary_identity: u64,
    persistent_identity: Option<u64>,
    face: i64,
    design_types: &[cadmpeg_f3d_native::records::entity_header::SegmentType],
) -> Option<cadmpeg_f3d_native::records::feature::patterns::DesignPlane> {
    bound_mirror_plane_in(
        primary_identity,
        persistent_identity,
        face,
        design_types,
        true,
    )
}

fn bound_mirror_plane_in(
    primary_identity: u64,
    persistent_identity: Option<u64>,
    face: i64,
    design_types: &[cadmpeg_f3d_native::records::entity_header::SegmentType],
    stored_previous: bool,
) -> Option<cadmpeg_f3d_native::records::feature::patterns::DesignPlane> {
    bound_mirror_plane_with_history_count(
        primary_identity,
        persistent_identity,
        face,
        design_types,
        stored_previous,
        1,
    )
}

fn bound_mirror_plane_with_history_count(
    primary_identity: u64,
    persistent_identity: Option<u64>,
    face: i64,
    design_types: &[cadmpeg_f3d_native::records::entity_header::SegmentType],
    stored_previous: bool,
    history_count: usize,
) -> Option<cadmpeg_f3d_native::records::feature::patterns::DesignPlane> {
    use cadmpeg_f3d_native::history_records::AsmHistoricalPlane;
    use cadmpeg_ir::math::{Point3, Vector3};
    let mut scope = cadmpeg_f3d_native::records::feature::scope::DesignParameterScope::try_empty(
        "f3d:Design/BulkStream.dat:scope#42",
        cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::Mirror,
        42,
    )
    .unwrap();
    scope
        .try_edit(|draft| {
            draft.history_state_id = Some(2);
            draft.previous_history_state_id = stored_previous.then_some(1);
            draft.layout_fixture_tail();
        })
        .unwrap();
    if let cadmpeg_f3d_native::records::feature::scope::DesignScopePayloadMut::Mirror(slot) =
        scope.payload_mut()
    {
        *slot = Some(
            json::from_value(cadmpeg_core::json!({
                "count": 2, "count_record_index": 11, "count_offset": 0,
                "stitch_tolerance": 0.001, "stitch_tolerance_record_index": 12,
                "stitch_tolerance_offset": 0, "seed_group_record_index": 20,
                "plane_group_record_index": 30, "plane_selection_record_index": 40
            }))
            .expect("mirror construction"),
        );
    }
    let group: cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup =
        json::from_value(cadmpeg_core::json!({
            "id": "f3d:Design/BulkStream.dat:group#30", "scope_record_index": 42,
            "scope_reference_ordinal": 0, "record_index": 30, "byte_offset": 0,
            "class_tag": "282", "members": [40], "member_offsets": [0],
            "frame": {"member_count_offset": 0, "opaque_index": 1,
                "opaque_index_offset": 18, "opaque_scalar": 0.0,
                "opaque_scalar_offset": 22, "variant": false},
            "role": 21_474_836_480u64, "role_offset": 0,
            "paired_class_tag": "261", "paired_byte_offset": 0
        }))
        .expect("mirror plane group");
    let operand: cadmpeg_f3d_native::records::topology::entity_selection::DesignEntitySelectionOperand =
        json::from_value(cadmpeg_core::json!({
            "id": "f3d:Design/BulkStream.dat:operand#40", "scope_record_index": 42,
            "group_record_index": 30, "group_member_ordinal": 0, "record_index": 40,
            "byte_offset": 0, "class_tag": "313", "asset_id": "0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d",
            "asset_id_offset": 0, "context_id": "1b2c3d4e-5f6a-4b7c-8d9e-0f1a2b3c4d5e", "context_id_offset": 0,
            "identity_record_index": 43, "identity_record_offset": 0,
            "primary_identity": primary_identity, "primary_identity_offset": 21,
            "next_record_index": 42, "next_byte_offset": 29
        }))
        .expect("mirror plane selection");
    let identities = persistent_identity
        .map(|local_id| {
            json::from_value::<
                cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandIdentity,
            >(cadmpeg_core::json!({
                "id": "f3d:Design/BulkStream.dat:operand-identity#50",
                "group_record_index": 30,
                "wrapper_record_indices": [50], "wrapper_byte_offsets": [500],
                "wrapper_class_tags": ["287"],
                "following_record_index": 51, "following_byte_offset": 524,
                "following_class_tag": "378",
                "persistent_identity": {
                    "local_id": local_id, "local_id_offset": 545,
                    "asset_id": "0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d", "asset_id_offset": 557,
                    "context_id": "1b2c3d4e-5f6a-4b7c-8d9e-0f1a2b3c4d5e", "context_id_offset": 633,
                    "tail_slot_present": false, "tail_slot_offset": 709,
                    "next_record_index": 52, "next_byte_offset": 724
                }
            }))
            .expect("plane identity")
        })
        .into_iter()
        .collect::<Vec<_>>();
    let histories = (0..history_count)
        .map(|ordinal| {
            let history_id = format!("history#{ordinal}");
            let state = |state_id, topology, next_ref| {
                (
                    AsmDeltaState {
                        id: format!("{history_id}:state#{state_id}"),
                        parent: history_id.clone(),
                        byte_offset: 0,
                        state_id,
                        version_flag: 1,
                        state_flag: 0,
                        previous_ref: None,
                        next_ref,
                        node_index: state_id,
                        partner_ref: None,
                        owner_ref: 0,
                        bulletin_boards: Vec::new(),
                        records: Vec::new(),
                        transition: None,
                    },
                    Some(topology),
                    Vec::new(),
                )
            };
            crate::test_support::history::history(
                history_id.clone(),
                0,
                None,
                false,
                vec![
                    state(2, AsmHistoricalTopology::default(), Some(1)),
                    state(
                        1,
                        AsmHistoricalTopology {
                            faces: vec![face].into(),
                            face_surfaces: vec![AsmHistoricalCarrierBinding {
                                entity: face,
                                carrier: 200,
                            }]
                            .into(),
                            surface_planes: vec![AsmHistoricalPlane {
                                surface: 200,
                                origin: Point3::new(1.0, 2.0, 3.0),
                                normal: Vector3::new(0.0, 0.0, 1.0),
                            }]
                            .into(),
                            ..Default::default()
                        },
                        None,
                    ),
                ],
            )
        })
        .collect::<Vec<_>>();
    bind_mirror_selection_planes(
        std::slice::from_mut(&mut scope),
        &crate::history::selection::MirrorSelectionInputs {
            groups: std::slice::from_ref(&group),
            operands: std::slice::from_ref(&operand),
            face_operands: &[],
            identities: &identities,
            histories: &histories,
            scope_histories: &HistoryDraft::default(),
            design_types,
        },
    );
    scope
        .mirror_construction()
        .expect("mirror construction")
        .plane
}

#[test]
fn a_mirror_plane_stays_unresolved_when_the_table_cannot_rule_out_an_origin() {
    let meta = "f3d:Design/MetaStream.dat";
    let origin = crate::test_support::origin_types::origin_design_types(meta, 39);
    let axis_only = &origin[..1];
    assert_eq!(bound_mirror_plane_with(42, None, 42, &[]), None);
    assert_eq!(bound_mirror_plane_with(42, None, 42, axis_only), None);
    assert_eq!(bound_mirror_plane_with(10, None, 10, &[]), None);
    assert_eq!(bound_mirror_plane_with(10, None, 10, axis_only), None);
    assert!(bound_mirror_plane_with(10, None, 10, &origin).is_some());
}

#[test]
fn a_mirror_plane_stays_unresolved_on_a_conflicting_registration_in_both_row_orders() {
    let meta = "f3d:Design/MetaStream.dat";
    let origin = crate::test_support::origin_types::origin_design_types(meta, 39);
    let other = crate::test_support::origin_types::other_type_row(meta, 42);
    let mut first = vec![other.clone()];
    first.extend(origin.iter().cloned());
    let mut last = origin;
    last.push(other);
    for types in [first, last] {
        assert_eq!(bound_mirror_plane_with(42, None, 42, &types), None);
    }
}

#[test]
fn an_origin_plane_identity_keeps_its_plane_when_an_asm_face_shares_it() {
    use cadmpeg_ir::math::{Point3, Vector3};
    let plane = |origin, normal| {
        cadmpeg_f3d_native::records::feature::patterns::DesignPlane::from_parts(
            cadmpeg_ir::scalar::FinitePoint3::new(origin).expect("finite plane origin"),
            cadmpeg_ir::scalar::FiniteVector3::new(normal).expect("finite plane normal"),
        )
    };
    let historical = plane(Point3::new(1.0, 2.0, 3.0), Vector3::new(0.0, 0.0, 1.0));
    assert_eq!(bound_mirror_plane(10, None, 10), historical);
    for (identity, normal) in [
        (42, Vector3::new(0.0, 0.0, 1.0)),
        (43, Vector3::new(0.0, 1.0, 0.0)),
        (44, Vector3::new(1.0, 0.0, 0.0)),
    ] {
        let origin = plane(Point3::new(0.0, 0.0, 0.0), normal);
        assert_eq!(
            bound_mirror_plane(identity, None, i64::try_from(identity).unwrap()),
            origin,
            "face {identity} shares the primary identity"
        );
        assert_eq!(
            bound_mirror_plane(identity, Some(10), 10),
            origin,
            "face 10 is the persistent identity of origin plane {identity}"
        );
    }
}

#[test]
fn a_compact_plane_selection_without_a_usable_face_assumes_the_next_work_plane() {
    use cadmpeg_f3d_native::records::feature::mirror::DesignMirrorPlaneFaceDefect;

    #[derive(Clone, Copy)]
    enum Surface {
        Plane,
        Cylinder,
        Unbound,
        Absent,
    }
    let construction = |proven_plane_scope: bool| {
        let mut construction = cadmpeg_core::json!({
            "count": 2, "count_record_index": 11, "count_offset": 0,
            "stitch_tolerance": 0.001, "stitch_tolerance_record_index": 12,
            "stitch_tolerance_offset": 0, "seed_group_record_index": 20,
            "plane_group_record_index": 30, "plane_selection_record_index": 40
        });
        if proven_plane_scope {
            construction["plane_scope_record_index"] = cadmpeg_core::json!(7);
            construction["plane_reference_offset"] = cadmpeg_core::json!(0);
        }
        json::from_value::<cadmpeg_f3d_native::records::feature::mirror::DesignMirrorConstruction>(
            construction,
        )
        .expect("mirror construction")
    };
    let group: cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup =
        json::from_value(cadmpeg_core::json!({
            "id": "f3d:Design/BulkStream.dat:group#30", "scope_record_index": 42,
            "scope_reference_ordinal": 0, "record_index": 30, "byte_offset": 0,
            "class_tag": "282", "members": [40], "member_offsets": [0],
            "frame": {"member_count_offset": 0, "opaque_index": 1,
                "opaque_index_offset": 18, "opaque_scalar": 0.0,
                "opaque_scalar_offset": 22, "variant": false},
            "role": 21_474_836_480u64, "role_offset": 0,
            "paired_class_tag": "261", "paired_byte_offset": 0
        }))
        .expect("mirror plane group");
    let topology = |surface: Surface| match surface {
        Surface::Absent => AsmHistoricalTopology::default(),
        Surface::Unbound => AsmHistoricalTopology {
            faces: vec![10].into(),
            ..Default::default()
        },
        Surface::Plane | Surface::Cylinder => AsmHistoricalTopology {
            faces: vec![10].into(),
            face_surfaces: vec![AsmHistoricalCarrierBinding {
                entity: 10,
                carrier: 20,
            }]
            .into(),
            surface_planes: if matches!(surface, Surface::Plane) {
                vec![cadmpeg_f3d_native::history_records::AsmHistoricalPlane {
                    surface: 20,
                    origin: cadmpeg_ir::math::Point3::new(1.0, 2.0, 3.0),
                    normal: cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0),
                }]
                .into()
            } else {
                Vec::new().into()
            },
            surface_radii: if matches!(surface, Surface::Cylinder) {
                vec![
                    cadmpeg_f3d_native::history_records::AsmHistoricalSurfaceRadius {
                        surface: 20,
                        radius: 2.0,
                    },
                ]
                .into()
            } else {
                Vec::new().into()
            },
            ..Default::default()
        },
    };
    let history = |id: &str, current: Surface, previous: Surface| {
        crate::test_support::history::history(
            id.into(),
            0,
            None,
            false,
            [(2, current), (1, previous)]
                .into_iter()
                .map(|(state_id, surface)| {
                    (
                        AsmDeltaState {
                            id: format!("{id}:state#{state_id}"),
                            parent: id.into(),
                            byte_offset: 0,
                            state_id,
                            version_flag: 1,
                            state_flag: 0,
                            previous_ref: None,
                            next_ref: (state_id == 2).then_some(1),
                            node_index: state_id,
                            partner_ref: None,
                            owner_ref: 0,
                            bulletin_boards: Vec::new(),
                            records: Vec::new(),
                            transition: None,
                        },
                        Some(topology(surface)),
                        Vec::new(),
                    )
                })
                .collect(),
        )
    };
    let bound = |primary_identity: u64,
                 histories: &[cadmpeg_f3d_native::history_records::AsmHistory],
                 proven_plane_scope: bool| {
        let mut scope =
            cadmpeg_f3d_native::records::feature::scope::DesignParameterScope::try_empty(
                "f3d:Design/BulkStream.dat:scope#42",
                cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::Mirror,
                42,
            )
            .unwrap();
        scope
            .try_edit(|draft| {
                draft.history_state_id = Some(2);
                draft.previous_history_state_id = Some(1);
                draft.layout_fixture_tail();
            })
            .unwrap();
        if let cadmpeg_f3d_native::records::feature::scope::DesignScopePayloadMut::Mirror(slot) =
            scope.payload_mut()
        {
            *slot = Some(construction(proven_plane_scope));
        }
        let operand: cadmpeg_f3d_native::records::topology::entity_selection::DesignEntitySelectionOperand =
            json::from_value(cadmpeg_core::json!({
                "id": "f3d:Design/BulkStream.dat:operand#40", "scope_record_index": 42,
                "group_record_index": 30, "group_member_ordinal": 0, "record_index": 40,
                "byte_offset": 0, "class_tag": "313", "asset_id": "0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d",
                "asset_id_offset": 0, "context_id": "1b2c3d4e-5f6a-4b7c-8d9e-0f1a2b3c4d5e", "context_id_offset": 0,
                "identity_record_index": 43, "identity_record_offset": 0,
                "primary_identity": primary_identity, "primary_identity_offset": 21,
                "next_record_index": 42, "next_byte_offset": 29
            }))
            .expect("mirror plane selection");
        let types =
            crate::test_support::origin_types::origin_design_types("f3d:Design/MetaStream.dat", 39);
        bind_mirror_selection_planes(
            std::slice::from_mut(&mut scope),
            &crate::history::selection::MirrorSelectionInputs {
                groups: std::slice::from_ref(&group),
                operands: std::slice::from_ref(&operand),
                face_operands: &[],
                identities: &[],
                histories,
                scope_histories: &HistoryDraft::default(),
                design_types: &types,
            },
        );
        let construction = scope.mirror_construction().expect("mirror construction");
        (
            construction.plane.is_some(),
            construction.assumed_plane_scope.as_ref().map(|assumed| {
                (
                    assumed.scope_record_index,
                    assumed.identity_offset,
                    assumed
                        .unusable_faces
                        .iter()
                        .map(|face| (face.history_id.clone(), face.face_slot, face.defect))
                        .collect::<Vec<_>>(),
                )
            }),
        )
    };
    let cylinder = history("history", Surface::Cylinder, Surface::Cylinder);
    let face = |defect| vec![("history".to_owned(), 10, defect)];
    assert_eq!(
        bound(60, std::slice::from_ref(&cylinder), false),
        (false, Some((61, 21, Vec::new())))
    );
    assert_eq!(
        bound(10, std::slice::from_ref(&cylinder), false),
        (
            false,
            Some((11, 21, face(DesignMirrorPlaneFaceDefect::NotPlanar)))
        )
    );
    assert_eq!(
        bound(
            10,
            &[history("history", Surface::Cylinder, Surface::Absent)],
            false
        ),
        (
            false,
            Some((
                11,
                21,
                face(DesignMirrorPlaneFaceDefect::AbsentFromPrecedingState)
            ))
        )
    );
    assert_eq!(
        bound(10, std::slice::from_ref(&cylinder), true),
        (false, None),
        "a plane reference outranks the assumed WorkPlane"
    );
    assert_eq!(
        bound(
            10,
            &[history("history", Surface::Unbound, Surface::Unbound)],
            false
        ),
        (false, None),
        "an unreadable candidate face voids the assumed WorkPlane"
    );
    assert_eq!(
        bound(
            10,
            &[history("history", Surface::Plane, Surface::Plane)],
            false
        ),
        (true, None)
    );
    assert_eq!(
        bound(
            10,
            &[
                cylinder.clone(),
                history("history-b", Surface::Plane, Surface::Plane)
            ],
            false
        ),
        (false, None),
        "a planar candidate face voids the assumed WorkPlane"
    );
    assert_eq!(
        bound(40, std::slice::from_ref(&cylinder), false),
        (false, None)
    );
}

#[test]
fn a_construction_plane_identity_names_its_work_plane_without_an_assumption() {
    let meta = "f3d:Design/MetaStream.dat";
    let history = crate::test_support::history::history(
        "history".into(),
        0,
        None,
        false,
        [2, 1]
            .into_iter()
            .map(|state_id| {
                (
                    AsmDeltaState {
                        id: format!("history:state#{state_id}"),
                        parent: "history".into(),
                        byte_offset: 0,
                        state_id,
                        version_flag: 1,
                        state_flag: 0,
                        previous_ref: None,
                        next_ref: (state_id == 2).then_some(1),
                        node_index: state_id,
                        partner_ref: None,
                        owner_ref: 0,
                        bulletin_boards: Vec::new(),
                        records: Vec::new(),
                        transition: None,
                    },
                    Some(AsmHistoricalTopology::default()),
                    Vec::new(),
                )
            })
            .collect(),
    );
    let group: cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup =
        json::from_value(cadmpeg_core::json!({
            "id": "f3d:Design/BulkStream.dat:group#30", "scope_record_index": 42,
            "scope_reference_ordinal": 0, "record_index": 30, "byte_offset": 0,
            "class_tag": "282", "members": [40], "member_offsets": [0],
            "frame": {"member_count_offset": 0, "opaque_index": 1,
                "opaque_index_offset": 18, "opaque_scalar": 0.0,
                "opaque_scalar_offset": 22, "variant": false},
            "role": 21_474_836_480u64, "role_offset": 0,
            "paired_class_tag": "261", "paired_byte_offset": 0
        }))
        .expect("mirror plane group");
    let bound_in = |histories: &[AsmHistory],
                    types: Vec<cadmpeg_f3d_native::records::entity_header::SegmentType>,
                    plane_scope: u32| {
        let mut mirror =
            cadmpeg_f3d_native::records::feature::scope::DesignParameterScope::try_empty(
                "f3d:Design/BulkStream.dat:scope#42",
                cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::Mirror,
                42,
            )
            .unwrap();
        mirror
            .try_edit(|draft| {
                draft.history_state_id = Some(2);
                draft.previous_history_state_id = Some(1);
                draft.layout_fixture_tail();
            })
            .unwrap();
        if let cadmpeg_f3d_native::records::feature::scope::DesignScopePayloadMut::Mirror(slot) =
            mirror.payload_mut()
        {
            *slot = Some({
                let mut construction = cadmpeg_core::json!({
                    "count": 2, "count_record_index": 11, "count_offset": 0,
                    "stitch_tolerance": 0.001, "stitch_tolerance_record_index": 12,
                    "stitch_tolerance_offset": 0, "seed_group_record_index": 20,
                    "plane_group_record_index": 30, "plane_selection_record_index": 40
                });
                if plane_scope == 500 {
                    construction["plane_scope_record_index"] = cadmpeg_core::json!(plane_scope);
                    construction["plane_reference_offset"] = cadmpeg_core::json!(0);
                }
                json::from_value(construction).expect("mirror construction")
            });
        }
        let mut work_plane =
            cadmpeg_f3d_native::records::feature::scope::DesignParameterScope::try_empty(
                &format!("f3d:Design/BulkStream.dat:scope#{plane_scope}"),
                cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::WorkPlane,
                plane_scope,
            )
            .unwrap();
        if let cadmpeg_f3d_native::records::feature::scope::DesignScopePayloadMut::WorkPlane(slot) =
            work_plane.payload_mut()
        {
            *slot = Some(
                cadmpeg_f3d_native::records::feature::scope::DesignWorkPlaneTransform {
                    work_plane_transform: [
                        [0.0, 0.0, 1.0, 0.5],
                        [0.0, 1.0, 0.0, 0.0],
                        [-1.0, 0.0, 0.0, 0.0],
                        [0.0, 0.0, 0.0, 1.0],
                    ]
                    .try_into()
                    .unwrap(),
                    work_plane_transform_offset: 0,
                    reference: None,
                    work_plane_construction: None,
                    input_selections: None,
                    work_plane_entity: (plane_scope == 371).then_some(368),
                },
            );
        }
        let operand: cadmpeg_f3d_native::records::topology::entity_selection::DesignEntitySelectionOperand =
            json::from_value(cadmpeg_core::json!({
                "id": "f3d:Design/BulkStream.dat:operand#40", "scope_record_index": 42,
                "group_record_index": 30, "group_member_ordinal": 0, "record_index": 40,
                "byte_offset": 0, "class_tag": "313", "asset_id": "0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d",
                "asset_id_offset": 0, "context_id": "1b2c3d4e-5f6a-4b7c-8d9e-0f1a2b3c4d5e", "context_id_offset": 0,
                "identity_record_index": 43, "identity_record_offset": 0,
                "primary_identity": 368, "primary_identity_offset": 21,
                "next_record_index": 42, "next_byte_offset": 29
            }))
            .expect("mirror plane selection");
        let mut scopes = [mirror, work_plane];
        bind_mirror_selection_planes(
            &mut scopes,
            &crate::history::selection::MirrorSelectionInputs {
                groups: std::slice::from_ref(&group),
                operands: std::slice::from_ref(&operand),
                face_operands: &[],
                identities: &[],
                histories,
                scope_histories: &HistoryDraft::default(),
                design_types: &types,
            },
        );
        let construction = scopes[0]
            .mirror_construction()
            .expect("mirror construction");
        (
            construction
                .construction_plane_scope
                .map(|selected| (selected.scope_record_index, selected.identity_offset)),
            construction.plane.is_some(),
            construction.assumed_plane_scope.is_some(),
        )
    };
    let bound = |types, plane_scope| bound_in(std::slice::from_ref(&history), types, plane_scope);
    let plane_types = || {
        let mut types = crate::test_support::origin_types::origin_design_types(meta, 39);
        types.push(crate::test_support::origin_types::plane_row(meta, 368));
        types.extend(
            (363..=367)
                .map(|entity| crate::test_support::origin_types::other_type_row(meta, entity)),
        );
        types
    };
    assert_eq!(bound(plane_types(), 369), (Some((369, 21)), false, false));
    // The plane entity 368 references the scope 371.
    assert_eq!(bound(plane_types(), 371), (Some((371, 21)), false, false));
    // The binding does not need the history states of the Mirror.
    assert_eq!(
        bound_in(&[], plane_types(), 369),
        (Some((369, 21)), false, false)
    );
    let mut other_types = crate::test_support::origin_types::origin_design_types(meta, 39);
    other_types.extend(
        (363..=368).map(|entity| crate::test_support::origin_types::other_type_row(meta, entity)),
    );
    assert_eq!(bound(other_types, 369), (None, false, true));
    let mut conflicting = plane_types();
    conflicting.push(crate::test_support::origin_types::other_type_row(meta, 368));
    assert_eq!(bound(conflicting, 369), (None, false, false));
    assert_eq!(bound(plane_types(), 500), (None, false, false));
    let mut partial_run = crate::test_support::origin_types::origin_design_types(meta, 39);
    partial_run.push(crate::test_support::origin_types::plane_row(meta, 368));
    assert_eq!(bound(partial_run.clone(), 369), (None, false, false));
    let mut every_origin_listed = partial_run;
    every_origin_listed.push(crate::test_support::origin_types::component_row(meta, [1]));
    assert_eq!(
        bound(every_origin_listed, 369),
        (Some((369, 21)), false, false)
    );
}

#[test]
fn a_construction_plane_scope_excludes_an_assumed_scope_and_a_different_plane_reference() {
    let construction = |extra: serde_json::Value| {
        let mut construction = cadmpeg_core::json!({
            "count": 2, "count_record_index": 11, "count_offset": 0,
            "stitch_tolerance": 0.001, "stitch_tolerance_record_index": 12,
            "stitch_tolerance_offset": 0, "seed_group_record_index": 20,
            "plane_group_record_index": 30, "plane_selection_record_index": 40,
            "construction_plane_scope": {"scope_record_index": 369, "identity_offset": 21}
        });
        for (key, value) in extra.as_object().unwrap() {
            construction[key] = value.clone();
        }
        json::from_value::<cadmpeg_f3d_native::records::feature::mirror::DesignMirrorConstruction>(
            construction,
        )
    };
    assert!(construction(cadmpeg_core::json!({})).is_ok());
    assert!(construction(cadmpeg_core::json!({
        "plane_scope_record_index": 369, "plane_reference_offset": 0
    }))
    .is_ok());
    assert!(construction(cadmpeg_core::json!({
        "plane_scope_record_index": 500, "plane_reference_offset": 0
    }))
    .is_err());
    assert!(construction(cadmpeg_core::json!({
        "assumed_plane_scope": {"scope_record_index": 500, "identity_offset": 21, "unusable_faces": []}
    }))
    .is_err());
}

#[test]
fn an_origin_plane_selection_outranks_a_face_reading_with_a_later_recipe() {
    let meta = "f3d:Design/MetaStream.dat";
    let types = crate::test_support::origin_types::origin_design_types(meta, 39);
    let history = crate::test_support::history::history(
        "history".into(),
        0,
        None,
        false,
        [2, 1]
            .into_iter()
            .map(|state_id| {
                (
                    AsmDeltaState {
                        id: format!("history:state#{state_id}"),
                        parent: "history".into(),
                        byte_offset: 0,
                        state_id,
                        version_flag: 1,
                        state_flag: 0,
                        previous_ref: None,
                        next_ref: (state_id == 2).then_some(1),
                        node_index: state_id,
                        partner_ref: None,
                        owner_ref: 0,
                        bulletin_boards: Vec::new(),
                        records: Vec::new(),
                        transition: None,
                    },
                    Some(AsmHistoricalTopology::default()),
                    Vec::new(),
                )
            })
            .collect(),
    );
    let group: cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup =
        json::from_value(cadmpeg_core::json!({
            "id": "f3d:Design/BulkStream.dat:group#100", "scope_record_index": 42,
            "scope_reference_ordinal": 0, "record_index": 100, "byte_offset": 0,
            "class_tag": "282", "members": [110], "member_offsets": [0],
            "frame": {"member_count_offset": 0, "opaque_index": 1,
                "opaque_index_offset": 18, "opaque_scalar": 0.0,
                "opaque_scalar_offset": 22, "variant": false},
            "role": 21_474_836_480u64, "role_offset": 0,
            "paired_class_tag": "261", "paired_byte_offset": 0
        }))
        .expect("mirror plane group");
    let operand: cadmpeg_f3d_native::records::topology::entity_selection::DesignEntitySelectionOperand =
        json::from_value(cadmpeg_core::json!({
            "id": "f3d:Design/BulkStream.dat:operand#110", "scope_record_index": 42,
            "group_record_index": 100, "group_member_ordinal": 0, "record_index": 110,
            "byte_offset": 0, "class_tag": "414", "asset_id": "0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d",
            "asset_id_offset": 0, "context_id": "1b2c3d4e-5f6a-4b7c-8d9e-0f1a2b3c4d5e", "context_id_offset": 0,
            "identity_record_index": 113, "identity_record_offset": 0,
            "primary_identity": 44, "primary_identity_offset": 21,
            "next_record_index": 114, "next_byte_offset": 29
        }))
        .expect("mirror plane selection");
    let plane = |recipe_program_offset: u64| {
        let mut face = crate::test_support::history::bounded_face_operand(Vec::new());
        face.recipe_program_offset = recipe_program_offset;
        let mut mirror =
            cadmpeg_f3d_native::records::feature::scope::DesignParameterScope::try_empty(
                "f3d:Design/BulkStream.dat:scope#42",
                cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::Mirror,
                42,
            )
            .unwrap();
        mirror
            .try_edit(|draft| {
                draft.history_state_id = Some(2);
                draft.previous_history_state_id = Some(1);
                draft.layout_fixture_tail();
            })
            .unwrap();
        if let cadmpeg_f3d_native::records::feature::scope::DesignScopePayloadMut::Mirror(slot) =
            mirror.payload_mut()
        {
            *slot = Some(
                json::from_value(cadmpeg_core::json!({
                    "count": 2, "count_record_index": 11, "count_offset": 0,
                    "stitch_tolerance": 0.001, "stitch_tolerance_record_index": 12,
                    "stitch_tolerance_offset": 0, "seed_group_record_index": 20,
                    "plane_group_record_index": 100, "plane_selection_record_index": 110
                }))
                .expect("mirror construction"),
            );
        }
        let mut scopes = [mirror];
        bind_mirror_selection_planes(
            &mut scopes,
            &crate::history::selection::MirrorSelectionInputs {
                groups: std::slice::from_ref(&group),
                operands: std::slice::from_ref(&operand),
                face_operands: std::slice::from_ref(&face),
                identities: &[],
                histories: std::slice::from_ref(&history),
                scope_histories: &HistoryDraft::default(),
                design_types: &types,
            },
        );
        scopes[0]
            .mirror_construction()
            .expect("mirror construction")
            .plane
            .map(|plane| *plane.normal().as_raw())
    };
    assert_eq!(
        plane(32),
        Some(cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0))
    );
    assert_eq!(plane(20), None);
}

#[test]
fn origin_mirror_planes_do_not_require_a_unique_history_pair() {
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::scalar::{FinitePoint3, FiniteVector3};

    let types =
        crate::test_support::origin_types::origin_design_types("f3d:Design/MetaStream.dat", 39);
    for (identity, normal) in [
        (42, Vector3::new(0.0, 0.0, 1.0)),
        (43, Vector3::new(0.0, 1.0, 0.0)),
        (44, Vector3::new(1.0, 0.0, 0.0)),
    ] {
        let expected = cadmpeg_f3d_native::records::feature::patterns::DesignPlane::from_parts(
            FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).unwrap(),
            FiniteVector3::new(normal).unwrap(),
        )
        .unwrap();
        for history_count in [0, 2] {
            for stored_previous in [false, true] {
                assert_eq!(
                    bound_mirror_plane_with_history_count(
                        identity,
                        None,
                        10,
                        &types,
                        stored_previous,
                        history_count
                    ),
                    Some(expected),
                );
            }
        }
    }
}

#[test]
fn historical_mirror_planes_still_require_a_unique_history_pair() {
    let types =
        crate::test_support::origin_types::origin_design_types("f3d:Design/MetaStream.dat", 39);
    assert!(bound_mirror_plane_with(10, None, 10, &types).is_some());
    for history_count in [0, 2] {
        assert_eq!(
            bound_mirror_plane_with_history_count(10, None, 10, &types, true, history_count),
            None
        );
        assert_eq!(
            bound_mirror_plane_with_history_count(40, None, 10, &types, true, history_count),
            None
        );
        assert_eq!(
            bound_mirror_plane_with_history_count(42, None, 10, &[], true, history_count),
            None
        );
    }
}
