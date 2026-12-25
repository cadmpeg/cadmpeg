// SPDX-License-Identifier: Apache-2.0
use crate::history::{
    selection::bind_mirror_selection_planes, selection::design_geometry_origin_plane,
    selection::historical_loop_plane, selection::historical_mirror_plane,
};
use crate::history_records::{
    AsmDeltaState, AsmHistoricalCarrierBinding, AsmHistoricalTopology, AsmHistory,
};
use crate::records::topology::body_recipe::AsmHistoricalEntityKind;
use cadmpeg_core::serde_erase::json;
use std::collections::HashMap;

#[test]
fn mirror_plane_candidate_uses_unique_primary_when_persistent_identity_is_absent() {
    let candidate = |history_id: &str, face_slot| {
        crate::records::topology::entity_selection::DesignEntitySelectionFaceCandidate {
            history_id: history_id.into(),
            historical: crate::records::topology::fillet::HistoricalBinding {
                kind: crate::records::topology::body_recipe::AsmHistoricalEntityKind::Loop,
                entity_ref: face_slot + 100,
                state_ids: vec![2, 1],
            },
            face_slot,
        }
    };
    {
        let unique = |primary: Vec<_>, persistent: Vec<_>| {
            super::super::selection::unique_mirror_plane_candidate(primary, persistent)
        };
        let primary = candidate("history-a", 10);
        assert_eq!(
            unique(vec![primary.clone()], Vec::new()),
            Some(primary.clone())
        );

        let second_primary = candidate("history-b", 20);
        assert_eq!(
            unique(vec![primary.clone(), second_primary.clone()], Vec::new()),
            None
        );
        assert_eq!(
            unique(
                vec![primary, second_primary.clone()],
                vec![second_primary.clone()],
            ),
            Some(second_primary.clone())
        );
        assert_eq!(
            unique(
                vec![candidate("history-a", 10), second_primary.clone()],
                vec![candidate("history-a", 11), second_primary],
            ),
            None
        );
    };
}

#[test]
fn mirror_plane_binding_falls_back_when_identity_has_no_persistent_value() {
    use crate::history_records::AsmHistoricalPlane;
    use cadmpeg_ir::math::{Point3, Vector3};
    let mut scope = crate::records::feature::scope::DesignParameterScope::empty(
        "f3d:Design/BulkStream.dat:scope#42",
        crate::records::feature::scope::DesignFeatureKind::Mirror,
        42,
    );
    scope
        .try_edit(|draft| {
            draft.history_state_id = Some(2);
            draft.previous_history_state_id = Some(1);
            draft.layout_fixture_tail();
        })
        .unwrap();
    if let crate::records::feature::scope::DesignScopePayloadMut::Mirror(slot) = scope.payload_mut()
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
    let group: crate::records::topology::construction::DesignConstructionOperandGroup =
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
    let mut operand: crate::records::topology::entity_selection::DesignEntitySelectionOperand =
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
            crate::history_records::AsmDeltaState {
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
                crate::history_records::AsmHistoricalTopology::default(),
                Some(1),
            ),
            state(
                1,
                crate::history_records::AsmHistoricalTopology {
                    faces: vec![10].into(),
                    face_surfaces: vec![crate::history_records::AsmHistoricalCarrierBinding {
                        entity: 10,
                        carrier: 20,
                    }]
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
        bind_mirror_selection_planes(
            std::slice::from_mut(&mut scope),
            std::slice::from_ref(&group),
            std::slice::from_ref(&operand),
            &[],
            &[],
            (std::slice::from_ref(&history), &HashMap::new()),
            &crate::test_support::origin_types::origin_design_types(
                "f3d:Design/MetaStream.dat",
                39,
            ),
        );
    };

    let construction = scope.mirror_construction().expect("mirror construction");
    assert_eq!(
        construction.plane,
        crate::records::feature::patterns::DesignPlane::from_parts(
            cadmpeg_ir::units::FinitePoint3::new(Point3::new(1.0, 2.0, 3.0))
                .expect("finite plane origin"),
            cadmpeg_ir::units::FiniteVector3::new(Vector3::new(0.0, 0.0, 1.0))
                .expect("finite plane normal")
        )
    );

    operand.primary_identity = 44;
    {
        bind_mirror_selection_planes(
            std::slice::from_mut(&mut scope),
            std::slice::from_ref(&group),
            std::slice::from_ref(&operand),
            &[],
            &[],
            (std::slice::from_ref(&history), &HashMap::new()),
            &crate::test_support::origin_types::origin_design_types(
                "f3d:Design/MetaStream.dat",
                39,
            ),
        );
    };

    let construction = scope.mirror_construction().expect("mirror construction");
    assert_eq!(
        construction.plane,
        crate::records::feature::patterns::DesignPlane::from_parts(
            cadmpeg_ir::units::FinitePoint3::new(Point3::new(0.0, 0.0, 0.0))
                .expect("finite plane origin"),
            cadmpeg_ir::units::FiniteVector3::new(Vector3::new(1.0, 0.0, 0.0))
                .expect("finite plane normal")
        )
    );
}

#[test]
fn design_geometry_origin_plane_ids_use_coordinate_planes() {
    use cadmpeg_ir::math::{Point3, Vector3};

    for (ordinal, normal) in [
        (0, Vector3::new(0.0, 0.0, 1.0)),
        (1, Vector3::new(0.0, 1.0, 0.0)),
        (2, Vector3::new(1.0, 0.0, 0.0)),
    ] {
        let plane = design_geometry_origin_plane(ordinal).expect("origin plane");
        assert_eq!(plane.origin, Point3::new(0.0, 0.0, 0.0));
        assert_eq!(plane.normal, normal);
    }
    assert!(design_geometry_origin_plane(3).is_none());
}

#[test]
fn historical_loop_plane_requires_coincident_axis_bearing_curves() {
    use crate::history_records::{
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
    use crate::history_records::AsmHistoricalPlane;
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
        crate::records::topology::entity_selection::DesignEntitySelectionFaceCandidate {
            history_id: "history".into(),
            historical: crate::records::topology::fillet::HistoricalBinding {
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
        Err(crate::history_records::AsmTransitionError::UnsortedFamily)
    );
    assert!(historical_mirror_plane(&candidate, 1, &[history]).is_none());
}

/// Bind a Mirror plane selection against a history whose preceding state has
/// one planar face with identity `face` through `(1, 2, 3)` normal to `+z`.
fn bound_mirror_plane(
    primary_identity: u64,
    persistent_identity: Option<u64>,
    face: i64,
) -> Option<crate::records::feature::patterns::DesignPlane> {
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
    design_types: &[crate::records::entity_header::SegmentType],
) -> Option<crate::records::feature::patterns::DesignPlane> {
    bound_mirror_plane_in(
        primary_identity,
        persistent_identity,
        face,
        design_types,
        true,
    )
}

/// `bound_mirror_plane_with` for a scope that stores its preceding state
/// when `stored_previous` is set, and otherwise leaves it to the history.
fn bound_mirror_plane_in(
    primary_identity: u64,
    persistent_identity: Option<u64>,
    face: i64,
    design_types: &[crate::records::entity_header::SegmentType],
    stored_previous: bool,
) -> Option<crate::records::feature::patterns::DesignPlane> {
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
    design_types: &[crate::records::entity_header::SegmentType],
    stored_previous: bool,
    history_count: usize,
) -> Option<crate::records::feature::patterns::DesignPlane> {
    use crate::history_records::AsmHistoricalPlane;
    use cadmpeg_ir::math::{Point3, Vector3};
    let mut scope = crate::records::feature::scope::DesignParameterScope::empty(
        "f3d:Design/BulkStream.dat:scope#42",
        crate::records::feature::scope::DesignFeatureKind::Mirror,
        42,
    );
    scope
        .try_edit(|draft| {
            draft.history_state_id = Some(2);
            draft.previous_history_state_id = stored_previous.then_some(1);
            draft.layout_fixture_tail();
        })
        .unwrap();
    if let crate::records::feature::scope::DesignScopePayloadMut::Mirror(slot) = scope.payload_mut()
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
    let group: crate::records::topology::construction::DesignConstructionOperandGroup =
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
    let operand: crate::records::topology::entity_selection::DesignEntitySelectionOperand =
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
                crate::records::topology::construction::DesignConstructionOperandIdentity,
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
        std::slice::from_ref(&group),
        std::slice::from_ref(&operand),
        &[],
        &identities,
        (&histories, &HashMap::new()),
        design_types,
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
fn a_mirror_plane_stays_unresolved_on_a_member_missing_from_a_partial_run() {
    let meta = "f3d:Design/MetaStream.dat";
    let mut types = crate::test_support::origin_types::origin_design_types(meta, 39);
    types.extend(crate::test_support::origin_types::origin_design_types(
        meta, 900,
    ));
    types.pop();
    assert_eq!(bound_mirror_plane_with(903, None, 903, &types), None);
    assert!(bound_mirror_plane_with(10, None, 10, &types).is_some());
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
fn a_conflicting_identity_between_contradictory_neighbours_stays_unresolved() {
    use crate::test_support::origin_types::{origin_design_types, other_type_row, plane_row};
    let meta = "f3d:Design/MetaStream.dat";
    let neighbours = || {
        let mut types = origin_design_types(meta, 39);
        types.push(other_type_row(meta, 899));
        types.push(other_type_row(meta, 901));
        types
    };
    let mut plane_first = neighbours();
    plane_first.push(plane_row(meta, 900));
    plane_first.push(other_type_row(meta, 900));
    let mut other_first = neighbours();
    other_first.push(other_type_row(meta, 900));
    other_first.push(plane_row(meta, 900));
    assert_eq!(bound_mirror_plane_with(900, None, 900, &plane_first), None);
    assert_eq!(bound_mirror_plane_with(900, None, 900, &other_first), None);

    let mut proven_other = neighbours();
    proven_other.push(other_type_row(meta, 900));
    assert!(bound_mirror_plane_with(900, None, 900, &proven_other).is_some());
}

#[test]
fn an_origin_axis_identity_does_not_resolve_a_mirror_plane_through_history() {
    let origin =
        crate::test_support::origin_types::origin_design_types("f3d:Design/MetaStream.dat", 39);
    assert_eq!(bound_mirror_plane_with(40, None, 40, &origin), None);
}

#[test]
fn an_origin_plane_identity_keeps_its_plane_when_an_asm_face_shares_it() {
    use cadmpeg_ir::math::{Point3, Vector3};
    let plane = |origin, normal| {
        crate::records::feature::patterns::DesignPlane::from_parts(
            cadmpeg_ir::units::FinitePoint3::new(origin).expect("finite plane origin"),
            cadmpeg_ir::units::FiniteVector3::new(normal).expect("finite plane normal"),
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
    use crate::records::feature::mirror::DesignMirrorPlaneFaceDefect;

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
        json::from_value::<crate::records::feature::mirror::DesignMirrorConstruction>(construction)
            .expect("mirror construction")
    };
    let group: crate::records::topology::construction::DesignConstructionOperandGroup =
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
                vec![crate::history_records::AsmHistoricalPlane {
                    surface: 20,
                    origin: cadmpeg_ir::math::Point3::new(1.0, 2.0, 3.0),
                    normal: cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0),
                }]
                .into()
            } else {
                Vec::new().into()
            },
            surface_radii: if matches!(surface, Surface::Cylinder) {
                vec![crate::history_records::AsmHistoricalSurfaceRadius {
                    surface: 20,
                    radius: 2.0,
                }]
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
                 histories: &[crate::history_records::AsmHistory],
                 proven_plane_scope: bool| {
        let mut scope = crate::records::feature::scope::DesignParameterScope::empty(
            "f3d:Design/BulkStream.dat:scope#42",
            crate::records::feature::scope::DesignFeatureKind::Mirror,
            42,
        );
        scope
            .try_edit(|draft| {
                draft.history_state_id = Some(2);
                draft.previous_history_state_id = Some(1);
                draft.layout_fixture_tail();
            })
            .unwrap();
        if let crate::records::feature::scope::DesignScopePayloadMut::Mirror(slot) =
            scope.payload_mut()
        {
            *slot = Some(construction(proven_plane_scope));
        }
        let operand: crate::records::topology::entity_selection::DesignEntitySelectionOperand =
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
        bind_mirror_selection_planes(
            std::slice::from_mut(&mut scope),
            std::slice::from_ref(&group),
            std::slice::from_ref(&operand),
            &[],
            &[],
            (histories, &HashMap::new()),
            &crate::test_support::origin_types::origin_design_types(
                "f3d:Design/MetaStream.dat",
                39,
            ),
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
    let group: crate::records::topology::construction::DesignConstructionOperandGroup =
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
                    types: Vec<crate::records::entity_header::SegmentType>,
                    plane_scope: u32| {
        let mut mirror = crate::records::feature::scope::DesignParameterScope::empty(
            "f3d:Design/BulkStream.dat:scope#42",
            crate::records::feature::scope::DesignFeatureKind::Mirror,
            42,
        );
        mirror
            .try_edit(|draft| {
                draft.history_state_id = Some(2);
                draft.previous_history_state_id = Some(1);
                draft.layout_fixture_tail();
            })
            .unwrap();
        if let crate::records::feature::scope::DesignScopePayloadMut::Mirror(slot) =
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
        let mut work_plane = crate::records::feature::scope::DesignParameterScope::empty(
            &format!("f3d:Design/BulkStream.dat:scope#{plane_scope}"),
            crate::records::feature::scope::DesignFeatureKind::WorkPlane,
            plane_scope,
        );
        if let crate::records::feature::scope::DesignScopePayloadMut::WorkPlane(slot) =
            work_plane.payload_mut()
        {
            *slot = Some(crate::records::feature::scope::DesignWorkPlaneTransform {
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
            });
        }
        let operand: crate::records::topology::entity_selection::DesignEntitySelectionOperand =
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
            std::slice::from_ref(&group),
            std::slice::from_ref(&operand),
            &[],
            &[],
            (histories, &HashMap::new()),
            &types,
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
        json::from_value::<crate::records::feature::mirror::DesignMirrorConstruction>(construction)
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
    let group: crate::records::topology::construction::DesignConstructionOperandGroup =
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
    let operand: crate::records::topology::entity_selection::DesignEntitySelectionOperand =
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
        let mut mirror = crate::records::feature::scope::DesignParameterScope::empty(
            "f3d:Design/BulkStream.dat:scope#42",
            crate::records::feature::scope::DesignFeatureKind::Mirror,
            42,
        );
        mirror
            .try_edit(|draft| {
                draft.history_state_id = Some(2);
                draft.previous_history_state_id = Some(1);
                draft.layout_fixture_tail();
            })
            .unwrap();
        if let crate::records::feature::scope::DesignScopePayloadMut::Mirror(slot) =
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
            std::slice::from_ref(&group),
            std::slice::from_ref(&operand),
            std::slice::from_ref(&face),
            &[],
            (std::slice::from_ref(&history), &HashMap::new()),
            &types,
        );
        scopes[0]
            .mirror_construction()
            .expect("mirror construction")
            .plane
            .map(|plane| *plane.normal().as_raw())
    };
    // The YZ origin plane, identity 44 of the run from 39.
    assert_eq!(
        plane(32),
        Some(cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0))
    );
    assert_eq!(plane(20), None);
}

#[test]
fn a_mirror_scope_without_a_stored_preceding_state_takes_it_from_its_history() {
    use cadmpeg_ir::math::{Point3, Vector3};
    let meta = "f3d:Design/MetaStream.dat";
    let origin = crate::test_support::origin_types::origin_design_types(meta, 39);
    // Identity 44 is the YZ origin plane.
    let yz = bound_mirror_plane_in(44, None, 10, &origin, false).expect("origin plane");
    assert_eq!(*yz.normal().as_raw(), Vector3::new(1.0, 0.0, 0.0));
    assert_eq!(yz.origin().get(), Point3::new(0.0, 0.0, 0.0));
    // A historical face resolves in the header's preceding state.
    assert_eq!(
        bound_mirror_plane_in(10, None, 10, &origin, false),
        bound_mirror_plane_in(10, None, 10, &origin, true),
    );
    assert!(bound_mirror_plane_in(10, None, 10, &origin, false).is_some());
}

#[test]
fn origin_mirror_planes_do_not_require_a_unique_history_pair() {
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::units::{FinitePoint3, FiniteVector3};

    let types =
        crate::test_support::origin_types::origin_design_types("f3d:Design/MetaStream.dat", 39);
    for (identity, normal) in [
        (42, Vector3::new(0.0, 0.0, 1.0)),
        (43, Vector3::new(0.0, 1.0, 0.0)),
        (44, Vector3::new(1.0, 0.0, 0.0)),
    ] {
        let expected = crate::records::feature::patterns::DesignPlane::from_parts(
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
