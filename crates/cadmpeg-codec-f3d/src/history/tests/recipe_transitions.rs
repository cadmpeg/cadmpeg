// SPDX-License-Identifier: Apache-2.0
//! History-module unit tests.

use crate::history::binding_histories::BindingHistories;
use crate::history::face_operand_history::bind_face_operand_history_candidates;
use crate::history::face_resolution::{
    historical_brep_source, select_legacy_extrude_face_candidate, LegacyFaceResolution,
};
use crate::records::topology::body_recipe::AsmHistoricalEntityKind;
use crate::records::topology::extrude_selection::DesignOperandRole;
use crate::test_support::operand_group_frame;
use std::collections::HashMap;

#[test]
fn thread_face_group_uses_first_reference_transition_candidates() {
    use crate::history_records::{
        AsmDeltaState, AsmHistoricalCarrierBinding, AsmHistoricalCylinder, AsmHistoricalTopology,
    };
    use crate::records::{
        dimensions::DesignRecipeReference,
        feature::{
            scope::DesignParameterScope,
            thread::{DesignThreadConstruction, DesignThreadForm},
        },
        recipes::ConstructionRecipeKind,
        topology::{
            construction::DesignConstructionOperandGroup,
            construction::DesignConstructionOperandGroupFrame, face::DesignFaceOperand,
        },
    };
    use cadmpeg_ir::ids::FaceId;
    use cadmpeg_ir::math::{Point3, Vector3};

    let face = |slot| FaceId::mint(format!("f3d:brep:entity#{slot}")).expect("identity grammar");
    let scope_id = "f3d:Design/BulkStream.dat:scope#42";
    let mut scope = DesignParameterScope::empty(
        scope_id,
        crate::records::feature::scope::DesignFeatureKind::Thread,
        42,
    );
    scope
        .try_edit(|draft| {
            draft.history_state_id = Some(2);
            draft.previous_history_state_id = Some(1);
            draft.layout_fixture_tail();
        })
        .unwrap();

    let group = DesignConstructionOperandGroup::try_from(
        crate::records::topology::construction::DesignConstructionOperandGroupDraft {
            id: "f3d:Design/BulkStream.dat:operand-group#100".into(),
            scope_record_index: 42,
            scope_reference_ordinal: 0,
            record_index: 100,
            byte_offset: 1_000,
            class_tag: crate::records::references::DesignClassTag::try_from("297".to_owned())
                .unwrap(),
            members: vec![crate::records::identity::Located {
                value: 200,
                offset: 1_010,
            }],
            lost_edge_references: Vec::new(),
            frame: DesignConstructionOperandGroupFrame::try_from(operand_group_frame(1_008, 1_048))
                .unwrap(),
            operand_role:
                crate::records::topology::construction::DesignConstructionOperandRole::Other(
                    DesignOperandRole::ROLE_0X10,
                ),
            role_offset: 1_030,
            paired_class_tag: crate::records::references::DesignClassTag::try_from(
                "259".to_owned(),
            )
            .unwrap(),
            paired_byte_offset: 1_100,
        },
    )
    .unwrap();
    let reference = |token: &str, design_reference, candidates: &[i64]| DesignRecipeReference {
        selector: 1,
        selector_offset: 1_411,
        token: token.into(),
        token_integer: 0,
        discriminator: 0,
        token_offset: 1_415,
        design_reference,
        design_reference_offset: 1_420,
        candidate_faces: candidates.iter().copied().map(face).collect(),
        candidate_edges: Vec::new(),
        alternate_selector_faces: Vec::new(),
        alternate_selector_edges: Vec::new(),
        operand_offset: None,
    };
    let operand =
        DesignFaceOperand::try_new(crate::records::topology::face::DesignFaceOperandDraft {
            id: "f3d:Design/BulkStream.dat:design-face-operand#200".into(),
            scope_record_index: 42,
            scope_reference_ordinal: 1,
            group: Some(crate::records::topology::body_recipe::DesignOperandGroup {
                group_record_index: 100,
                group_member_ordinal: 0,
            }),
            record_index: 200,
            byte_offset: 1_200,
            class_tag: crate::records::references::DesignClassTag::try_from("297".to_owned())
                .unwrap(),
            paired_byte_offset: 1_300,
            paired_class_tag: crate::records::references::DesignClassTag::try_from(
                "259".to_owned(),
            )
            .unwrap(),
            recipe_record_index: 203,
            recipe_record_byte_offset: 1_400,
            recipe_id: "f3d:Design/BulkStream.dat:construction-recipe#203".into(),
            recipe_prefix_offset: 1_411,
            recipe_prefix_bytes: Vec::new(),
            recipe_references: vec![reference("3", 203, &[7, 8]), reference("-1", 199, &[9, 10])],
            recipe_kind: ConstructionRecipeKind::BoundedFace,
            recipe_program_offset: 1_430,
            recipe_program: vec![0, -1, 2],

            recipe_nodes: Vec::new(),
            candidate_faces: [7, 8, 9, 10].into_iter().map(face).collect(),
            unreferenced_candidate_faces: [9, 10].into_iter().map(face).collect(),
            alternate_selector_candidate_faces: Vec::new(),
            preceding_candidate_faces: Vec::new(),
            changed_candidate_faces: Vec::new(),
            historical_support_contexts: Vec::new(),
            resolved_face_slots: Vec::new(),
            resolved_active_face: None,
            next_record_index: 204,
            next_byte_offset: 1_500,
        })
        .unwrap();

    let state = |state_id, topology, next_ref| {
        (
            AsmDeltaState {
                id: format!("f3d:history:state#{state_id}"),
                parent: "f3d:history".into(),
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
    let mut history = crate::test_support::history::history(
        "f3d:history".into(),
        0,
        None,
        false,
        vec![
            state(2, AsmHistoricalTopology::default(), Some(1)),
            state(
                1,
                AsmHistoricalTopology {
                    faces: vec![7, 8, 9, 10].into(),
                    persistent_subentity_tags: [
                        (7, "3", 203),
                        (8, "3", 203),
                        (9, "-1", 199),
                        (10, "-1", 199),
                    ]
                    .into_iter()
                    .map(|(entity_ref, token, design_reference)| {
                        crate::history_records::AsmHistoricalPersistentSubentityTag {
                            entity_kind: AsmHistoricalEntityKind::Face,
                            entity_ref,
                            selector: 17,
                            token: token.into(),
                            token_integer: 0,
                            discriminator: 0,
                            design_references: vec![design_reference].into(),
                            ordinal: 0,
                        }
                    })
                    .collect(),
                    ..AsmHistoricalTopology::default()
                },
                None,
            ),
        ],
    );

    let result_topology = history
        .topology(&history.states()[1])
        .unwrap()
        .as_ref()
        .clone();
    crate::test_support::history::edit(&mut history, 1, |_, versions| {
        *versions = [7, 8, 9, 10]
            .into_iter()
            .map(|entity_ref| crate::history_records::AsmEntityVersion {
                entity_ref,
                record_ref: entity_ref,
            })
            .collect();
    });
    crate::test_support::history::edit(&mut history, 0, |topology, versions| {
        *topology = result_topology;
        *versions = [7, 8, 9, 10]
            .into_iter()
            .map(|entity_ref| crate::history_records::AsmEntityVersion {
                entity_ref,
                record_ref: if entity_ref == 7 { 107 } else { entity_ref },
            })
            .collect();
    });
    let mut operands = vec![operand.clone()];
    crate::test_support::with_decode_context(|decode_ctx| {
        bind_face_operand_history_candidates(
            decode_ctx,
            &mut operands,
            std::slice::from_ref(&scope),
            std::slice::from_ref(&group),
            &[],
            BindingHistories::Shared(std::slice::from_ref(&history)),
            &HashMap::new(),
        )
    })
    .unwrap();
    assert_eq!(operands[0].preceding_candidate_faces, [face(7), face(8)]);
    assert_eq!(operands[0].changed_candidate_faces, [face(7)]);
    assert_eq!(operands[0].resolved_face_slots, [7]);

    let mut cylinder_scope = scope.clone();
    if let crate::records::feature::scope::DesignScopePayloadMut::Thread(slot) =
        cylinder_scope.payload_mut()
    {
        *slot = Some(DesignThreadConstruction {
            angle: crate::records::feature::thread::DesignThreadAngle::SIXTY,
            form: DesignThreadForm::Standard,
            class: cadmpeg_core::text::NonBlankString::new("6g").unwrap(),
            designation_offset: 0,
            designation: cadmpeg_core::text::NonBlankString::new("M4x0.7").unwrap(),
            nominal_size: crate::records::feature::thread::DesignThreadNominalSize::try_from(
                "4.0".to_owned(),
            )
            .expect("nominal size"),
            profile: cadmpeg_core::text::NonBlankString::new("ISO Metric profile").unwrap(),
            pitch: cadmpeg_ir::scalar::PositiveReal::new(0.07).unwrap(),
            face_group_record_indices: vec![100],
            diameters: crate::records::feature::thread::DesignThreadDiameters::new(0.4, 0.2, 0.3)
                .unwrap(),
            modeled: false,
            full_length: None,
            extended: None,
        });
    }
    let mut cylinder_operand = operand.clone();
    cylinder_operand.recipe_references[0].candidate_faces =
        vec![FaceId::mint("f3d:brep/input/brep:entity#999").expect("identity grammar")];
    cylinder_operand.candidate_faces = cylinder_operand.recipe_references[0]
        .candidate_faces
        .clone();
    let mut cylinder_history = history.clone();
    cylinder_history.id = "f3d:Breps.BlobParts/BREP.input:asm-history#1".into();
    crate::test_support::history::edit(&mut cylinder_history, 1, |topology, _| {
        topology.surfaces = vec![70, 80].into();
        topology.face_surfaces = vec![
            AsmHistoricalCarrierBinding {
                entity: 7,
                carrier: 70,
            },
            AsmHistoricalCarrierBinding {
                entity: 8,
                carrier: 80,
            },
        ]
        .into();
        topology.surface_cylinders = vec![
            AsmHistoricalCylinder {
                surface: 70,
                origin: Point3::new(0.0, 0.0, 0.0),
                axis: Vector3::new(0.0, 0.0, 1.0),
                radius: 1.5,
            },
            AsmHistoricalCylinder {
                surface: 80,
                origin: Point3::new(0.0, 0.0, 0.0),
                axis: Vector3::new(0.0, 0.0, 1.0),
                radius: 3.0,
            },
        ]
        .into();
    });
    let cylinders = cylinder_history
        .topology(&cylinder_history.states()[1])
        .unwrap()
        .as_ref()
        .clone();
    crate::test_support::history::edit(&mut cylinder_history, 0, |topology, _| {
        *topology = cylinders;
    });
    let mut cylinder_operands = vec![cylinder_operand];
    crate::test_support::with_decode_context(|decode_ctx| {
        bind_face_operand_history_candidates(
            decode_ctx,
            &mut cylinder_operands,
            std::slice::from_ref(&cylinder_scope),
            std::slice::from_ref(&group),
            &[],
            BindingHistories::Shared(std::slice::from_ref(&cylinder_history)),
            &HashMap::new(),
        )
    })
    .unwrap();
    assert_eq!(cylinder_operands[0].resolved_face_slots, [7]);

    let mut stale_active_operand = cylinder_operands[0].clone();
    stale_active_operand.recipe_references[0]
        .candidate_faces
        .push(FaceId::mint("f3d:brep/input/brep:entity#998").expect("identity grammar"));
    let mut stale_active_operands = vec![stale_active_operand];
    crate::test_support::with_decode_context(|decode_ctx| {
        bind_face_operand_history_candidates(
            decode_ctx,
            &mut stale_active_operands,
            std::slice::from_ref(&cylinder_scope),
            std::slice::from_ref(&group),
            &[],
            BindingHistories::Shared(std::slice::from_ref(&cylinder_history)),
            &HashMap::new(),
        )
    })
    .unwrap();
    assert_eq!(stale_active_operands[0].resolved_face_slots, [7]);

    let mut ambiguous_geometry_history = cylinder_history;
    crate::test_support::history::edit(&mut ambiguous_geometry_history, 0, |_, versions| {
        versions
            .iter_mut()
            .find(|v| v.entity_ref == 8)
            .unwrap()
            .record_ref = 108;
    });
    crate::test_support::history::edit(&mut ambiguous_geometry_history, 1, |topology, _| {
        topology.surface_cylinders[1].radius = 1.6;
    });
    let mut ambiguous_geometry_operands = vec![cylinder_operands.remove(0)];
    crate::test_support::with_decode_context(|decode_ctx| {
        bind_face_operand_history_candidates(
            decode_ctx,
            &mut ambiguous_geometry_operands,
            &[cylinder_scope],
            std::slice::from_ref(&group),
            &[],
            BindingHistories::Shared(&[ambiguous_geometry_history]),
            &HashMap::new(),
        )
    })
    .unwrap();
    assert!(ambiguous_geometry_operands[0]
        .resolved_face_slots
        .is_empty());

    let mut unrelated_group = group;
    unrelated_group.operand_role =
        crate::records::topology::construction::DesignConstructionOperandRole::Other(
            DesignOperandRole::FACES,
        );
    let mut rejected = vec![operand];
    crate::test_support::with_decode_context(|decode_ctx| {
        bind_face_operand_history_candidates(
            decode_ctx,
            &mut rejected,
            &[scope],
            &[unrelated_group],
            &[],
            BindingHistories::Shared(&[history]),
            &HashMap::new(),
        )
    })
    .unwrap();
    assert_eq!(rejected[0].preceding_candidate_faces, [face(9), face(10)]);
    assert!(rejected[0].changed_candidate_faces.is_empty());
    assert!(rejected[0].resolved_face_slots.is_empty());
}

#[test]
fn an_external_thread_face_may_exceed_the_major_radius_before_the_resize() {
    use crate::history::face_resolution::resolve_thread_face_by_transition;
    use crate::history_records::{
        AsmDeltaState, AsmHistoricalCarrierBinding, AsmHistoricalCylinder, AsmHistoricalTopology,
    };
    use crate::records::feature::{
        scope::{DesignFeatureKind, DesignParameterScope},
        thread::{DesignThreadConstruction, DesignThreadDiameters, DesignThreadExtended},
    };
    use cadmpeg_ir::ids::FaceId;
    use cadmpeg_ir::math::{Point3, Vector3};
    use std::collections::HashSet;

    let topology = |radii: &[f64]| {
        let slots = (0..radii.len())
            .map(|slot| i64::try_from(slot).unwrap())
            .collect::<Vec<_>>();
        AsmHistoricalTopology {
            faces: slots.clone().into(),
            surfaces: slots.iter().map(|slot| 100 + slot).collect(),
            face_surfaces: slots
                .iter()
                .map(|slot| AsmHistoricalCarrierBinding {
                    entity: *slot,
                    carrier: 100 + slot,
                })
                .collect(),
            surface_cylinders: slots
                .iter()
                .zip(radii)
                .map(|(slot, radius)| AsmHistoricalCylinder {
                    surface: 100 + slot,
                    origin: Point3::new(0.0, 0.0, 0.0),
                    axis: Vector3::new(0.0, 0.0, 1.0),
                    radius: *radius,
                })
                .collect(),
            ..AsmHistoricalTopology::default()
        }
    };
    let history = crate::test_support::history::history(
        "f3d:Breps.BlobParts/BREP.input:asm-history#1".into(),
        0,
        None,
        false,
        vec![(
            AsmDeltaState {
                id: "f3d:history:state#1".into(),
                parent: "f3d:history".into(),
                byte_offset: 0,
                state_id: 1,
                version_flag: 1,
                state_flag: 0,
                previous_ref: None,
                next_ref: None,
                node_index: 1,
                partner_ref: None,
                owner_ref: 0,
                bulletin_boards: Vec::new(),
                records: Vec::new(),
                transition: None,
            },
            Some(AsmHistoricalTopology::default()),
            Vec::new(),
        )],
    );
    let scope = |external: Option<bool>| {
        let mut scope = DesignParameterScope::empty(
            "f3d:Design/BulkStream.dat:scope#42",
            DesignFeatureKind::Thread,
            42,
        );
        scope
            .try_edit(
                crate::records::feature::scope::DesignParameterScopeDraft::layout_fixture_tail,
            )
            .unwrap();
        if let crate::records::feature::scope::DesignScopePayloadMut::Thread(slot) =
            scope.payload_mut()
        {
            let mut construction: DesignThreadConstruction =
                cadmpeg_core::serde_erase::json::from_value(cadmpeg_core::json!({
                    "form": "standard_extended", "class": "6g",
                    "designation_offset": 100,
                    "designation": "M8x1.25", "nominal_size_text": "8",
                    "nominal_size": 8.0, "profile": "ISO Metric profile",
                    "major_diameter": 0.7866, "minor_diameter": 0.6466,
                    "pitch_diameter": 0.7188, "pitch": 0.125, "modeled": true,
                    "angle": 60.0, "face_group_record_indices": [100],
                    "full_length": true,
                    "extended": {"external": true, "right_handed": true}
                }))
                .unwrap();
            construction.diameters = DesignThreadDiameters::new(0.7866, 0.6466, 0.7188).unwrap();
            construction.extended = external.map(|external| DesignThreadExtended {
                external,
                right_handed: None,
                end: None,
            });
            *slot = Some(construction);
        }
        scope
    };
    let candidates = [FaceId::mint("f3d:brep:entity#99").unwrap()];
    let resolve = |external, radii: &[f64], changed: &[i64]| {
        resolve_thread_face_by_transition(
            &scope(external),
            &candidates,
            &history,
            &topology(radii),
            &changed.iter().copied().collect::<HashSet<_>>(),
        )
    };
    assert_eq!(resolve(Some(true), &[3.9], &[0]), Some((0, false)));
    assert_eq!(resolve(Some(true), &[3.9625], &[0]), Some((0, true)));
    assert_eq!(resolve(Some(false), &[3.9625], &[0]), None);
    assert_eq!(resolve(None, &[3.9625], &[0]), None);
    assert_eq!(resolve(Some(true), &[3.9625, 4.5], &[0, 1]), None);
    assert_eq!(
        resolve(Some(true), &[3.9625, 3.9], &[0, 1]),
        Some((1, false))
    );
    assert_eq!(resolve(Some(true), &[3.0], &[0]), None);
}

#[test]
fn historical_brep_source_qualifies_state_local_candidates() {
    assert_eq!(
        historical_brep_source("f3d:asset/Breps.BlobParts/BREP.example.smbh:asm-delta-state#42"),
        Some("example.smbh")
    );
    assert_eq!(historical_brep_source("f3d:unqualified:state#42"), None);
}

#[test]
fn legacy_extrude_face_lane_prefers_history_then_source_identity() {
    use crate::history_records::AsmHistoricalTopology;
    use cadmpeg_ir::ids::FaceId;
    use std::collections::HashSet;

    let source_face = |source: &str, slot| {
        FaceId::mint(format!("f3d:brep/{source}/brep:entity#{slot}")).expect("identity grammar")
    };
    let active_candidates = vec![source_face("old", 10), source_face("new", 10)];
    assert_eq!(
        select_legacy_extrude_face_candidate(
            active_candidates.clone(),
            &AsmHistoricalTopology::default(),
            &HashSet::new(),
            Some("old"),
        ),
        Some(LegacyFaceResolution::Active(source_face("old", 10)))
    );
    assert_eq!(
        select_legacy_extrude_face_candidate(
            active_candidates,
            &AsmHistoricalTopology::default(),
            &HashSet::new(),
            Some("missing"),
        ),
        None
    );

    let historical_candidates = vec![
        FaceId::mint("f3d:brep:entity#20").expect("identity grammar"),
        source_face("new", 21),
    ];
    let topology = AsmHistoricalTopology {
        faces: vec![20, 21].into(),
        ..AsmHistoricalTopology::default()
    };
    let mut changed = HashSet::new();
    changed.insert(21);
    assert_eq!(
        select_legacy_extrude_face_candidate(
            historical_candidates,
            &topology,
            &changed,
            Some("new"),
        ),
        Some(LegacyFaceResolution::Historical(21))
    );
    assert_eq!(
        select_legacy_extrude_face_candidate(
            vec![FaceId::mint("f3d:brep:entity#20").expect("identity grammar")],
            &topology,
            &changed,
            None,
        ),
        Some(LegacyFaceResolution::Historical(20))
    );
}

#[test]
fn delete_face_resolves_deleted_bounded_face_candidates_and_rejects_kept_ones() {
    use crate::history_records::{
        AsmDeltaState, AsmHistoricalCoedge, AsmHistoricalRelation, AsmHistoricalTopology,
    };
    use crate::records::{
        feature::scope::{DesignFeatureKind, DesignParameterScope},
        topology::{construction::DesignConstructionOperandGroup, face::DesignFaceOperand},
    };
    use cadmpeg_core::serde_erase::json;

    let relation = |owner_ref, member_refs| AsmHistoricalRelation {
        owner_ref,
        member_refs,
    };
    let make_state = |state_id, faces: Vec<i64>, next_ref| {
        let mut topology = AsmHistoricalTopology {
            faces: faces.clone().into(),
            ..AsmHistoricalTopology::default()
        };
        for &face in &faces {
            let loop_slot = face * 10;
            let surface_slot = face * 10 + 1;
            let coedge_slot = face * 100;
            let edge_slot = face * 1000;
            topology.surfaces.push(surface_slot);
            topology.edges.push(edge_slot);
            topology
                .face_surfaces
                .push(crate::history_records::AsmHistoricalCarrierBinding {
                    entity: face,
                    carrier: surface_slot,
                });
            topology.face_loops.push(relation(face, vec![loop_slot]));
            topology
                .loop_coedges
                .push(relation(loop_slot, vec![coedge_slot]));
            topology.coedge_topology.push(AsmHistoricalCoedge {
                coedge: coedge_slot,
                owner_loop: loop_slot,
                edge: edge_slot,
                next: coedge_slot,
                previous: coedge_slot,
                radial_next: coedge_slot,
            });
        }
        (
            AsmDeltaState {
                id: format!("f3d:history:asm-delta-state#{state_id}"),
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
    let mut scope = DesignParameterScope::empty("f3d:scope#1", DesignFeatureKind::DeleteFace, 1);
    scope
        .try_edit(|draft| {
            draft.feature_ordinal_offset = draft.paired_byte_offset - 76;
            draft.history_state_id = Some(8);
            draft.previous_history_state_id = Some(7);
            draft.previous_history_state_id_offset = Some(draft.feature_ordinal_offset + 30);
        })
        .unwrap();
    let mut group: DesignConstructionOperandGroup = json::from_value(cadmpeg_core::json!({
        "id": "f3d:group#2",
        "scope_record_index": 1,
        "scope_reference_ordinal": 0,
        "record_index": 2,
        "byte_offset": 0,
        "class_tag": "338",
        "role": 0,
        "members": [3],
        "member_offsets": [0],
        "frame": {
            "member_count_offset": 0,
            "opaque_index": 1,
            "opaque_index_offset": 18,
            "opaque_scalar": 0.0,
            "opaque_scalar_offset": 22,
            "variant": false
        },
        "role_offset": 0,
        "paired_class_tag": "261",
        "paired_byte_offset": 0
    }))
    .unwrap();
    group.operand_role =
        crate::records::topology::construction::DesignConstructionOperandRole::Other(
            DesignOperandRole::ROLE_0X10,
        );
    let operand: DesignFaceOperand = json::from_value(cadmpeg_core::json!({
        "id": "f3d:face-operand#3",
        "scope_record_index": 1,
        "scope_reference_ordinal": 0,
        "group_record_index": 2,
        "group_member_ordinal": 0,
        "record_index": 3,
        "byte_offset": 0,
        "class_tag": "346",
        "paired_byte_offset": 16,
        "paired_class_tag": "262",
        "recipe_record_index": 6,
        "recipe_record_byte_offset": 32,
        "recipe_id": "f3d:recipe#6",
        "recipe_prefix_offset": 43,
        "recipe_prefix_bytes": "",
        "recipe_references": [],
        "recipe_kind": "bounded_face",
        "recipe_program_offset": 50,
        "recipe_program": [0, -1, 1],
        "recipe_node_offsets": [60],
        "recipe_nodes": [{
            "byte_offset": 60,
            "end_byte_offset": 72,
            "program": [-1, -1, 2]
        }],
        "candidate_faces": ["f3d:brep:entity#10"],
        "next_record_index": 7,
        "next_byte_offset": 160
    }))
    .unwrap();

    let changed_history = crate::test_support::history::history(
        "history".into(),
        0,
        None,
        false,
        vec![
            make_state(8, vec![20], Some(7)),
            make_state(7, vec![10, 20], None),
        ],
    );
    let scope_histories = HashMap::from([(scope.id.clone(), changed_history.id.clone())]);
    let mut resolved = vec![operand.clone()];
    crate::test_support::with_decode_context(|decode_ctx| {
        bind_face_operand_history_candidates(
            decode_ctx,
            &mut resolved,
            std::slice::from_ref(&scope),
            std::slice::from_ref(&group),
            &[],
            BindingHistories::Shared(std::slice::from_ref(&changed_history)),
            &scope_histories,
        )
    })
    .unwrap();
    assert_eq!(resolved[0].resolved_face_slots, [10]);

    // Healing changes candidate face 10 and keeps it. The one member selects
    // the deleted face where the operation deletes one, and no face where it
    // deletes two.
    let revised = |state_id, faces, next_ref, record_ref| {
        let (state, topology, _) = make_state(state_id, faces, next_ref);
        let versions = vec![crate::history_records::AsmEntityVersion {
            entity_ref: 10,
            record_ref,
        }];
        (state, topology, versions)
    };
    let assumed = [crate::loss::F3dLossCode::FeatureDeleteFaceTransitionFacesAssumed.kind()];
    for (deleted, selected, charged) in [
        (vec![30], vec![30], &assumed[..]),
        (vec![30, 40], vec![], &assumed[..0]),
    ] {
        let before = [10, 20].into_iter().chain(deleted.iter().copied());
        let kept_history = crate::test_support::history::history(
            "history".into(),
            0,
            None,
            false,
            vec![
                revised(8, vec![10, 20], Some(7), 2),
                revised(7, before.collect(), None, 1),
            ],
        );
        let faces = &kept_history.states()[0]
            .transition
            .as_ref()
            .unwrap()
            .topology
            .faces;
        assert_eq!(
            (&faces.updated[..], &faces.deleted[..]),
            (&[10][..], &deleted[..])
        );
        let mut kept = vec![operand.clone()];
        let losses = crate::test_support::with_decode_context(|decode_ctx| {
            bind_face_operand_history_candidates(
                decode_ctx,
                &mut kept,
                std::slice::from_ref(&scope),
                std::slice::from_ref(&group),
                &[],
                BindingHistories::Shared(std::slice::from_ref(&kept_history)),
                &scope_histories,
            )
        })
        .unwrap();
        assert_eq!(kept[0].resolved_face_slots, selected);
        let codes = losses.into_iter().map(|loss| loss.code);
        assert_eq!(codes.collect::<Vec<_>>(), charged);
    }

    // The operation keeps candidate face 10. The one member selects the one
    // face that the operation deletes, under a loss.
    let unrelated_history = crate::test_support::history::history(
        "history".into(),
        0,
        None,
        false,
        vec![
            make_state(8, vec![10], Some(7)),
            make_state(7, vec![10, 20], None),
        ],
    );
    let mut counted = vec![operand];
    let losses = crate::test_support::with_decode_context(|decode_ctx| {
        bind_face_operand_history_candidates(
            decode_ctx,
            &mut counted,
            &[scope],
            std::slice::from_ref(&group),
            &[],
            BindingHistories::Shared(std::slice::from_ref(&unrelated_history)),
            &scope_histories,
        )
    })
    .unwrap();
    assert_eq!(counted[0].resolved_face_slots, [20]);
    let codes = losses.into_iter().map(|loss| loss.code);
    assert_eq!(codes.collect::<Vec<_>>(), assumed);
}
