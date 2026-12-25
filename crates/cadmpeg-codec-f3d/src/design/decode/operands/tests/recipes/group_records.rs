// SPDX-License-Identifier: Apache-2.0

use crate::records::decal::DesignRecordHeader;
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use crate::records::recipes::{ConstructionRecipe, ConstructionRecipeKind};
use crate::records::topology::construction::DesignConstructionOperandGroup;
use crate::records::topology::extrude_selection::DesignOperandRole;
use crate::test_support::indexed_header;
use cadmpeg_core::serde_erase::json;

const STREAM: &str = "f3d:FusionAssetName[Active]/Design1/BulkStream.dat";

fn group(scope_record_index: u32, record_index: u32) -> DesignConstructionOperandGroup {
    json::from_value(cadmpeg_core::json!({
        "id": format!("{STREAM}:group#{scope_record_index}-{record_index}"),
        "scope_record_index": scope_record_index,
        "scope_reference_ordinal": 0,
        "record_index": record_index,
        "byte_offset": 1000,
        "class_tag": "332",
        "members": [],
        "member_offsets": [],
        "frame": {
            "member_count_offset": 1021,
            "opaque_index": 1,
            "opaque_index_offset": 1072,
            "opaque_scalar": 0.0,
            "opaque_scalar_offset": 1076,
            "variant": false
        },
        "role": DesignOperandRole::ROLE_0X10.raw(),
        "role_offset": 1054,
        "paired_class_tag": "259",
        "paired_byte_offset": 1125
    }))
    .unwrap()
}

#[test]
fn a_scope_group_record_is_not_a_face_operand() {
    let mut bytes = Vec::new();
    indexed_header(&mut bytes, *b"306", 100);
    indexed_header(&mut bytes, *b"259", 100);
    indexed_header(&mut bytes, *b"408", 101);
    indexed_header(&mut bytes, *b"414", 102);
    indexed_header(&mut bytes, *b"423", 103);
    let recipe_at = bytes.len() + 4;
    bytes.extend_from_slice(&24u32.to_le_bytes());
    bytes.extend_from_slice(b"bounded_face_recipe_data");
    for value in [0i32, -1, 4, -1, -1, 2, 7, -1, -1, 2, 8, -1, -1, 2, 9] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    indexed_header(&mut bytes, *b"306", 104);
    let mut scope = DesignParameterScope::empty(
        &format!("{STREAM}:design-parameter-scope#50"),
        DesignFeatureKind::Shell,
        50,
    );
    scope
        .try_edit(|draft| {
            draft.reference_members = crate::records::identity::ReferenceRun::unlocated(vec![100]);
            draft.layout_fixture_references();
            draft.layout_fixture_tail();
        })
        .unwrap();
    let header = DesignRecordHeader {
        id: format!("{STREAM}:design-record-header#100"),
        record_index: 100,
        class_tag: "306".to_owned().try_into().unwrap(),
        byte_offset: 0,
    };
    let recipe = ConstructionRecipe {
        id: format!("{STREAM}:construction-recipe#{recipe_at}"),
        byte_offset: u64::try_from(recipe_at).unwrap(),
        kind: ConstructionRecipeKind::BoundedFace,
        design: None,
        recipe_index: 0,
        record_index: None,
    };
    let archive = crate::test_support::body_reference_tail_fixture::archive(&bytes, &[]);
    crate::test_support::with_decode_context(|ctx| {
        crate::test_support::zip_fixture::with_scan(&archive, |scan| {
            let operands = |groups: &[DesignConstructionOperandGroup]| {
                crate::design::decode::operands::face_operands::decode_face_operands(
                    ctx,
                    scan,
                    std::slice::from_ref(&scope),
                    groups,
                    std::slice::from_ref(&header),
                    std::slice::from_ref(&recipe),
                    &[],
                )
                .unwrap()
                .0
                .iter()
                .map(crate::records::topology::face::DesignFaceOperand::record_index)
                .collect::<Vec<_>>()
            };
            assert_eq!(operands(&[]), [100]);
            assert_eq!(operands(&[group(51, 100)]), [100]);
            assert_eq!(operands(&[group(50, 200)]), [100]);
            assert!(operands(&[group(50, 100)]).is_empty());
        });
    });
}

#[test]
fn terminal_profile_member_cannot_borrow_the_next_group_recipe() {
    use crate::records::identity::{Located, ReferenceRun};
    use crate::records::topology::construction::DesignConstructionOperandRole;

    let mut bytes = Vec::new();
    for index in [100, 100, 101, 102, 103] {
        indexed_header(&mut bytes, *b"306", index);
    }
    let next_group_at = bytes.len();
    indexed_header(&mut bytes, *b"332", 190);
    let face_at = bytes.len();
    for index in [200, 200, 201, 202, 203] {
        indexed_header(&mut bytes, *b"306", index);
    }
    bytes.extend_from_slice(&16u32.to_le_bytes());
    let recipe_at = bytes.len();
    bytes.extend_from_slice(b"face_recipe_data");
    for value in [0i32, -1] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    indexed_header(&mut bytes, *b"306", 204);
    let mut scope = DesignParameterScope::empty(
        &format!("{STREAM}:design-parameter-scope#50"),
        DesignFeatureKind::Extrude,
        50,
    );
    scope
        .try_edit(|draft| {
            draft.frame_length = 192;
            draft.paired_byte_offset = 192;
            draft.reference_members = ReferenceRun::unlocated(vec![90, 100, 190, 200]);
            draft.layout_fixture_references();
            draft.layout_fixture_tail();
        })
        .unwrap();
    let groups: Vec<_> = [(90, 100), (190, 200)]
        .into_iter()
        .map(|(record_index, member)| {
            let mut group = group(50, record_index);
            group.operand_role = DesignConstructionOperandRole::ExtrudeProfile;
            group
                .try_set_members(vec![Located {
                    value: member,
                    offset: 1026,
                }])
                .unwrap();
            group
        })
        .collect();
    let headers: Vec<_> = [(100, 0), (190, next_group_at), (200, face_at)]
        .into_iter()
        .map(|(record_index, offset)| DesignRecordHeader {
            id: format!("{STREAM}:design-record-header#{offset}"),
            record_index,
            class_tag: "306".to_owned().try_into().unwrap(),
            byte_offset: u64::try_from(offset).unwrap(),
        })
        .collect();
    let recipe = ConstructionRecipe {
        id: format!("{STREAM}:construction-recipe#{recipe_at}"),
        byte_offset: u64::try_from(recipe_at).unwrap(),
        kind: ConstructionRecipeKind::Face,
        design: None,
        recipe_index: 0,
        record_index: None,
    };
    let archive = crate::test_support::body_reference_tail_fixture::archive(&bytes, &[]);
    crate::test_support::with_decode_context(|ctx| {
        crate::test_support::zip_fixture::with_scan(&archive, |scan| {
            let operands = crate::design::decode::operands::face_operands::decode_face_operands(
                ctx,
                scan,
                &[scope],
                &groups,
                &headers,
                &[recipe],
                &[],
            )
            .unwrap()
            .0;
            assert_eq!(
                operands
                    .iter()
                    .map(crate::records::topology::face::DesignFaceOperand::record_index)
                    .collect::<Vec<_>>(),
                [200]
            );
        });
    });
}

#[test]
fn terminal_face_member_cannot_borrow_the_next_group_recipe_in_any_family() {
    use crate::records::identity::{Located, ReferenceRun};
    use crate::records::topology::construction::DesignConstructionOperandRole;

    let mut bytes = Vec::new();
    for index in [100, 100, 101, 102, 103] {
        indexed_header(&mut bytes, *b"256", index);
    }
    let next_group_at = bytes.len();
    indexed_header(&mut bytes, *b"257", 190);
    let face_at = bytes.len();
    for index in [200, 200, 201, 202, 203] {
        indexed_header(&mut bytes, *b"256", index);
    }
    bytes.extend_from_slice(&24u32.to_le_bytes());
    let recipe_at = bytes.len();
    bytes.extend_from_slice(b"bounded_face_recipe_data");
    for value in [0i32, -1] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    let terminal_at = bytes.len();
    indexed_header(&mut bytes, *b"256", 204);
    let headers: Vec<_> = [(100, 0), (190, next_group_at), (200, face_at)]
        .into_iter()
        .map(|(record_index, offset)| DesignRecordHeader {
            id: format!("{STREAM}:design-record-header#{offset}"),
            record_index,
            class_tag: "256".to_owned().try_into().unwrap(),
            byte_offset: u64::try_from(offset).unwrap(),
        })
        .collect();
    let recipe = ConstructionRecipe {
        id: format!("{STREAM}:construction-recipe#{recipe_at}"),
        byte_offset: u64::try_from(recipe_at).unwrap(),
        kind: ConstructionRecipeKind::BoundedFace,
        design: None,
        recipe_index: 0,
        record_index: None,
    };
    let meta = crate::test_support::split_face::metadata(
        &[
            (
                "00000000-0000-0000-0000-000000000001",
                1,
                &[100, 101, 102, 103, 200, 201, 202, 203, 204],
            ),
            ("00000000-0000-0000-0000-000000000002", 1, &[190]),
        ],
        &[
            (100, 0),
            (101, 22),
            (102, 33),
            (103, 44),
            (190, 55),
            (200, 66),
            (201, 88),
            (202, 99),
            (203, 110),
            (204, u64::try_from(terminal_at).unwrap()),
        ],
        &[(100, 11), (200, 77)],
    );
    let archive = crate::test_support::body_reference_tail_fixture::archive(&bytes, &meta);
    for (kind, first_role, second_role) in [
        (
            DesignFeatureKind::SplitFace,
            DesignOperandRole::ROLE_0X21,
            DesignOperandRole::ROLE_0X10,
        ),
        (
            DesignFeatureKind::Draft,
            DesignOperandRole::ROLE_0X10,
            DesignOperandRole::ROLE_0X10,
        ),
        (
            DesignFeatureKind::SurfaceUntrim,
            DesignOperandRole::ROLE_0X9,
            DesignOperandRole::ROLE_0X9,
        ),
    ] {
        let mut scope =
            DesignParameterScope::empty(&format!("{STREAM}:design-parameter-scope#50"), kind, 50);
        scope
            .try_edit(|draft| {
                draft.frame_length = 192;
                draft.paired_byte_offset = 192;
                draft.reference_members = ReferenceRun::unlocated(vec![90, 100, 190, 200]);
                draft.layout_fixture_references();
                draft.layout_fixture_tail();
            })
            .unwrap();
        let groups: Vec<_> = [(90, 100, first_role), (190, 200, second_role)]
            .into_iter()
            .map(|(record_index, member, role)| {
                let mut group = group(50, record_index);
                group.operand_role = DesignConstructionOperandRole::Other(role);
                group
                    .try_set_members(vec![Located {
                        value: member,
                        offset: 1026,
                    }])
                    .unwrap();
                group
            })
            .collect();
        crate::test_support::with_decode_context(|ctx| {
            crate::test_support::zip_fixture::with_scan(&archive, |scan| {
                let operands =
                    crate::design::decode::operands::face_operands::decode_face_operands(
                        ctx,
                        scan,
                        std::slice::from_ref(&scope),
                        &groups,
                        &headers,
                        std::slice::from_ref(&recipe),
                        &[],
                    )
                    .unwrap()
                    .0;
                assert_eq!(
                    operands
                        .iter()
                        .map(crate::records::topology::face::DesignFaceOperand::record_index)
                        .collect::<Vec<_>>(),
                    [200]
                );
                assert_eq!(operands[0].group_record_index(), Some(190));
                assert_eq!(operands[0].group_member_ordinal(), Some(0));
                assert_eq!(operands[0].recipe_kind, ConstructionRecipeKind::BoundedFace);
            });
        });
    }
}

#[test]
fn sweep_profile_member_is_a_face_operand_only_as_a_topology_recipe() {
    use crate::records::identity::{Located, ReferenceRun};
    use crate::records::topology::construction::DesignConstructionOperandRole;

    let mut bytes = Vec::new();
    let face_at = bytes.len();
    for index in [200, 200, 201, 202, 203] {
        indexed_header(&mut bytes, *b"306", index);
    }
    bytes.extend_from_slice(&16u32.to_le_bytes());
    let recipe_at = bytes.len();
    bytes.extend_from_slice(b"face_recipe_data");
    for value in [0i32, -1] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    indexed_header(&mut bytes, *b"306", 204);
    let mut scope = DesignParameterScope::empty(
        &format!("{STREAM}:design-parameter-scope#50"),
        DesignFeatureKind::Sweep,
        50,
    );
    scope
        .try_edit(|draft| {
            draft.reference_members = ReferenceRun::unlocated(vec![190, 200]);
            draft.layout_fixture_references();
            draft.layout_fixture_tail();
        })
        .unwrap();
    let mut profile = group(50, 190);
    profile.operand_role = DesignConstructionOperandRole::Other(DesignOperandRole::PROFILE);
    profile
        .try_set_members(vec![Located {
            value: 200,
            offset: 1026,
        }])
        .unwrap();
    let header = DesignRecordHeader {
        id: format!("{STREAM}:design-record-header#{face_at}"),
        record_index: 200,
        class_tag: "306".to_owned().try_into().unwrap(),
        byte_offset: u64::try_from(face_at).unwrap(),
    };
    let recipe = ConstructionRecipe {
        id: format!("{STREAM}:construction-recipe#{recipe_at}"),
        byte_offset: u64::try_from(recipe_at).unwrap(),
        kind: ConstructionRecipeKind::Face,
        design: None,
        recipe_index: 0,
        record_index: None,
    };
    let member_type = |guid: &str| {
        crate::records::entity_header::SegmentType::try_new(
            "f3d:FusionAssetName[Active]/Design1/MetaStream.dat:design-type#0".to_owned(),
            crate::design::test_support::design_type(guid, None, 3, "Fusion", vec![200]),
        )
        .unwrap()
    };
    let archive = crate::test_support::body_reference_tail_fixture::archive(&bytes, &[]);
    crate::test_support::with_decode_context(|ctx| {
        crate::test_support::zip_fixture::with_scan(&archive, |scan| {
            let operands = |types: &[crate::records::entity_header::SegmentType]| {
                crate::design::decode::operands::face_operands::decode_face_operands(
                    ctx,
                    scan,
                    std::slice::from_ref(&scope),
                    std::slice::from_ref(&profile),
                    std::slice::from_ref(&header),
                    std::slice::from_ref(&recipe),
                    types,
                )
                .unwrap()
                .0
                .iter()
                .map(crate::records::topology::face::DesignFaceOperand::record_index)
                .collect::<Vec<_>>()
            };
            assert_eq!(
                operands(&[member_type(
                    crate::records::feature::path_features::pipe::RECIPE_GUID
                )]),
                [200]
            );
            assert_eq!(
                operands(&[member_type("4BD53E5A-0B3E-45E5-AE8B-02044306485A")]),
                [0_u32; 0]
            );
            assert_eq!(operands(&[]), [0_u32; 0]);
        });
    });
}

#[test]
fn a_pattern_face_seed_group_member_is_a_face_operand() {
    use crate::records::identity::{Located, ReferenceRun};

    let mut bytes = Vec::new();
    for index in [100, 100, 101, 102, 103] {
        indexed_header(&mut bytes, *b"306", index);
    }
    bytes.extend_from_slice(&24u32.to_le_bytes());
    let recipe_at = bytes.len();
    bytes.extend_from_slice(b"bounded_face_recipe_data");
    for value in [0i32, -1] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    indexed_header(&mut bytes, *b"306", 104);
    let mut scope = DesignParameterScope::empty(
        &format!("{STREAM}:design-parameter-scope#50"),
        DesignFeatureKind::RPattern,
        50,
    );
    scope
        .try_edit(|draft| {
            draft.reference_members = ReferenceRun::unlocated(vec![80, 90, 100]);
            draft.layout_fixture_references();
            draft.layout_fixture_tail();
        })
        .unwrap();
    let header = DesignRecordHeader {
        id: format!("{STREAM}:design-record-header#100"),
        record_index: 100,
        class_tag: "306".to_owned().try_into().unwrap(),
        byte_offset: 0,
    };
    let recipe = ConstructionRecipe {
        id: format!("{STREAM}:construction-recipe#{recipe_at}"),
        byte_offset: u64::try_from(recipe_at).unwrap(),
        kind: ConstructionRecipeKind::BoundedFace,
        design: None,
        recipe_index: 0,
        record_index: None,
    };
    let archive = crate::test_support::body_reference_tail_fixture::archive(&bytes, &[]);
    crate::test_support::with_decode_context(|ctx| {
        crate::test_support::zip_fixture::with_scan(&archive, |scan| {
            let operands = |ordinal: u32| {
                let mut seed = group(50, 90);
                seed.scope_reference_ordinal = ordinal;
                seed.try_set_members(vec![Located {
                    value: 100,
                    offset: 1026,
                }])
                .unwrap();
                crate::design::decode::operands::face_operands::decode_face_operands(
                    ctx,
                    scan,
                    std::slice::from_ref(&scope),
                    std::slice::from_ref(&seed),
                    std::slice::from_ref(&header),
                    std::slice::from_ref(&recipe),
                    &[],
                )
                .unwrap()
                .0
                .iter()
                .map(crate::records::topology::face::DesignFaceOperand::record_index)
                .collect::<Vec<_>>()
            };
            assert_eq!(operands(1), [100]);
            // The parameter owners can precede the group.
            assert_eq!(operands(4), [100]);
            assert!(operands(0).is_empty());
        });
    });
}

#[test]
fn surface_face_groups_retain_owned_face_recipe_members() {
    use crate::records::identity::{Located, ReferenceRun};
    use crate::records::topology::construction::DesignConstructionOperandRole;

    for (kind, role, refused_role) in [
        (
            DesignFeatureKind::SurfaceUntrim,
            DesignOperandRole::ROLE_0X9,
            DesignOperandRole::ROLE_0X10,
        ),
        (
            DesignFeatureKind::SurfaceTrim,
            DesignOperandRole::ROLE_0X9,
            DesignOperandRole::ROLE_0X21,
        ),
        (
            DesignFeatureKind::ReplaceFace,
            DesignOperandRole::ROLE_0X9,
            DesignOperandRole::ROLE_0X21,
        ),
        (
            DesignFeatureKind::ReplaceFace,
            DesignOperandRole::ROLE_0X10,
            DesignOperandRole::ROLE_0X21,
        ),
    ] {
        let mut bytes = Vec::new();
        for index in [100, 100, 101, 102, 103] {
            indexed_header(&mut bytes, *b"777", index);
        }
        bytes.extend_from_slice(&16u32.to_le_bytes());
        bytes.extend_from_slice(&16u32.to_le_bytes());
        let recipe_at = bytes.len();
        bytes.extend_from_slice(b"face_recipe_data");
        for value in [0i32, -1] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        indexed_header(&mut bytes, *b"777", 104);
        let mut scope =
            DesignParameterScope::empty(&format!("{STREAM}:design-parameter-scope#50"), kind, 50);
        scope
            .try_edit(|draft| {
                draft.reference_members = ReferenceRun::unlocated(vec![70, 90, 100]);
                draft.layout_fixture_references();
                draft.layout_fixture_tail();
            })
            .unwrap();
        let mut selection = group(50, 90);
        selection.scope_reference_ordinal = 1;
        selection.operand_role = DesignConstructionOperandRole::Other(role);
        selection
            .try_set_members(vec![Located {
                value: 100,
                offset: 1026,
            }])
            .unwrap();
        let header = DesignRecordHeader {
            id: format!("{STREAM}:design-record-header#0"),
            record_index: 100,
            class_tag: "777".to_owned().try_into().unwrap(),
            byte_offset: 0,
        };
        let recipe = ConstructionRecipe {
            id: format!("{STREAM}:construction-recipe#{recipe_at}"),
            byte_offset: u64::try_from(recipe_at).unwrap(),
            kind: ConstructionRecipeKind::Face,
            design: None,
            recipe_index: 0,
            record_index: None,
        };
        let archive = crate::test_support::body_reference_tail_fixture::archive(&bytes, &[]);
        crate::test_support::with_decode_context(|ctx| {
            crate::test_support::zip_fixture::with_scan(&archive, |scan| {
                let operands =
                    crate::design::decode::operands::face_operands::decode_face_operands(
                        ctx,
                        scan,
                        std::slice::from_ref(&scope),
                        std::slice::from_ref(&selection),
                        std::slice::from_ref(&header),
                        std::slice::from_ref(&recipe),
                        &[],
                    )
                    .unwrap()
                    .0;
                assert_eq!(operands.len(), 1);
                assert_eq!(operands[0].record_index(), 100);
                assert_eq!(operands[0].scope_record_index, 50);
                assert_eq!(operands[0].scope_reference_ordinal, 1);
                assert_eq!(operands[0].group_record_index(), Some(90));
                assert_eq!(operands[0].group_member_ordinal(), Some(0));
                assert_eq!(operands[0].recipe_kind, ConstructionRecipeKind::Face);
                selection.operand_role = DesignConstructionOperandRole::Other(refused_role);
                let unrelated =
                    crate::design::decode::operands::face_operands::decode_face_operands(
                        ctx,
                        scan,
                        std::slice::from_ref(&scope),
                        std::slice::from_ref(&selection),
                        std::slice::from_ref(&header),
                        std::slice::from_ref(&recipe),
                        &[],
                    )
                    .unwrap()
                    .0;
                assert!(unrelated.is_empty());
            });
        });
    }
}

#[test]
fn surface_untrim_loop_groups_retain_exact_edge_recipe_members() {
    use crate::records::identity::{Located, ReferenceRun};
    use crate::records::topology::construction::DesignConstructionOperandRole;

    let mut bytes = Vec::new();
    for index in [100, 100, 101, 102, 103] {
        indexed_header(&mut bytes, *b"777", index);
    }
    bytes.extend_from_slice(&16u32.to_le_bytes());
    let recipe_at = bytes.len();
    bytes.extend_from_slice(b"edge_recipe_data");
    for value in [-1i32, -1, 2, 0, -1, 1, -1, 7] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    indexed_header(&mut bytes, *b"777", 104);
    let mut scope = DesignParameterScope::empty(
        &format!("{STREAM}:design-parameter-scope#50"),
        DesignFeatureKind::SurfaceUntrim,
        50,
    );
    scope
        .try_edit(|draft| {
            draft.reference_members = ReferenceRun::unlocated(vec![70, 90, 100]);
            draft.layout_fixture_references();
            draft.layout_fixture_tail();
        })
        .unwrap();
    let mut selection = group(50, 90);
    selection.scope_reference_ordinal = 1;
    selection.operand_role = DesignConstructionOperandRole::Other(DesignOperandRole::ROLE_0X9);
    selection
        .try_set_members(vec![Located {
            value: 100,
            offset: 1026,
        }])
        .unwrap();
    let header = DesignRecordHeader {
        id: format!("{STREAM}:design-record-header#0"),
        record_index: 100,
        class_tag: "777".to_owned().try_into().unwrap(),
        byte_offset: 0,
    };
    let recipe = ConstructionRecipe {
        id: format!("{STREAM}:construction-recipe#{recipe_at}"),
        byte_offset: u64::try_from(recipe_at).unwrap(),
        kind: ConstructionRecipeKind::Edge,
        design: None,
        recipe_index: 0,
        record_index: None,
    };
    let archive = crate::test_support::body_reference_tail_fixture::archive(&bytes, &[]);
    crate::test_support::with_decode_context(|ctx| {
        crate::test_support::zip_fixture::with_scan(&archive, |scan| {
            let operands = crate::design::decode::operands::edge_operands::decode_edge_operands(
                ctx,
                scan,
                &[scope],
                &[selection],
                (&[header], &[]),
                &[recipe],
                &mut Vec::new(),
            )
            .unwrap();
            assert_eq!(operands.len(), 1);
            assert_eq!(operands[0].record_index(), 100);
            assert_eq!(operands[0].scope_record_index, 50);
            assert_eq!(operands[0].scope_reference_ordinal, 2);
            assert_eq!(operands[0].next_record_index, 104);
            assert_eq!(operands[0].recipe_program, [-1, -1, 2, 0, -1, 1, -1, 7]);
        });
    });
}

#[test]
fn a_corner_member_has_an_id_in_the_stream_of_its_group() {
    use crate::records::identity::{Located, ReferenceRun};
    use crate::records::topology::construction::DesignConstructionOperandRole;

    let mut bytes = Vec::new();
    for index in [100, 100, 101, 102, 103] {
        indexed_header(&mut bytes, *b"777", index);
    }
    bytes.extend_from_slice(&18u32.to_le_bytes());
    let recipe_at = bytes.len();
    bytes.extend_from_slice(b"vertex_recipe_data");
    for value in [-1i32, 3, 1, -1, 2, -1, 0, -1, 0, 0] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    indexed_header(&mut bytes, *b"777", 105);
    let mut scope = DesignParameterScope::empty(
        &format!("{STREAM}:design-parameter-scope#50"),
        DesignFeatureKind::Fillet,
        50,
    );
    scope
        .try_edit(|draft| {
            draft.reference_members = ReferenceRun::unlocated(vec![70, 90, 100]);
            draft.layout_fixture_references();
            draft.layout_fixture_tail();
        })
        .unwrap();
    let mut selection = group(50, 90);
    selection.scope_reference_ordinal = 1;
    selection.operand_role = DesignConstructionOperandRole::Other(DesignOperandRole::BODIES_B);
    selection
        .try_set_members(vec![Located {
            value: 100,
            offset: 1026,
        }])
        .unwrap();
    let header = DesignRecordHeader {
        id: format!("{STREAM}:design-record-header#0"),
        record_index: 100,
        class_tag: "777".to_owned().try_into().unwrap(),
        byte_offset: 0,
    };
    let recipe = ConstructionRecipe {
        id: format!("{STREAM}:construction-recipe#{recipe_at}"),
        byte_offset: u64::try_from(recipe_at).unwrap(),
        kind: ConstructionRecipeKind::Vertex,
        design: None,
        recipe_index: 0,
        record_index: None,
    };
    let archive = crate::test_support::body_reference_tail_fixture::archive(&bytes, &[]);
    crate::test_support::zip_fixture::with_scan(&archive, |scan| {
        let operands =
            crate::design::decode::operands::edge_operands::decode_edge_treatment_vertex_operands(
                scan,
                &[scope],
                &[selection],
                &[header],
                &[recipe],
            )
            .unwrap();
        let [corner] = operands.as_slice() else {
            panic!("one corner: {operands:?}");
        };
        assert_eq!(crate::ids::native_stream(&corner.id), Some(STREAM));
        assert_eq!(
            (corner.group_record_index, corner.group_member_ordinal),
            (90, 0)
        );
    });
}

#[test]
fn the_two_clause_tail_is_read_for_surface_patch_and_surface_extend() {
    use crate::test_support::two_clause_edge_recipe::decoded;

    for kind in [
        DesignFeatureKind::SurfacePatch,
        DesignFeatureKind::SurfaceExtend,
    ] {
        let operand = decoded(kind.clone()).operand;
        let structure = operand
            .surface_patch_recipe_structure
            .unwrap_or_else(|| panic!("{kind:?} tail"));
        let [first, second] = &structure.clauses;
        assert_eq!(first.face_reference_ordinals, [1]);
        assert_eq!(first.edge_reference_ordinals, [2, 0]);
        assert_eq!(second.face_reference_ordinals, [1]);
        assert_eq!(second.edge_reference_ordinals, [0, 3]);
    }
    for kind in [DesignFeatureKind::SurfaceOffset, DesignFeatureKind::Fillet] {
        let operand = decoded(kind.clone()).operand;
        assert!(operand.surface_patch_recipe_structure.is_none(), "{kind:?}");
    }
}

#[test]
fn a_surface_extend_tail_follows_the_clause_count_and_its_delimiter() {
    use crate::design::decode::operands::edge_operands::two_clause_recipe_structure;
    use crate::test_support::two_clause_edge_recipe::{decoded, PROGRAM};

    let references = decoded(DesignFeatureKind::SurfaceExtend)
        .operand
        .recipe_references;
    for (kind, read) in [
        (DesignFeatureKind::SurfacePatch, true),
        (DesignFeatureKind::SurfaceExtend, false),
    ] {
        let tail = |program: &[i32]| two_clause_recipe_structure(&kind, program, &references);
        assert!(tail(&PROGRAM).is_some(), "{kind:?}");
        for (word, value) in [(5, 1), (6, 1)] {
            let mut program = PROGRAM;
            program[word] = value;
            assert_eq!(tail(&program).is_some(), read, "{kind:?} {word}");
        }
    }
}

#[test]
fn a_face_count_past_the_recipe_words_reads_no_tail() {
    use crate::design::decode::operands::recipe_structure::{
        clause_face_count, surface_patch_recipe_structure,
    };
    use crate::test_support::two_clause_edge_recipe::PROGRAM;

    for (word, count) in [
        (-1, None),
        (0, None),
        (3, Some(3)),
        (4, None),
        (i32::MAX, None),
    ] {
        assert_eq!(clause_face_count(word, 7), count, "{word}");
    }
    let mut program = PROGRAM;
    program[7] = 24;
    assert!(surface_patch_recipe_structure(&program, 4).is_none());
}

/// The edge operands and the reported assumptions of one terminal group member
/// whose records have the indices `before_recipe`, with the records
/// `after_recipe` after its recipe. The record 500 is a Position scope without
/// ordered references.
fn terminal_member(before_recipe: &[u32], after_recipe: &[u32]) -> (usize, Vec<String>) {
    use crate::records::identity::{Located, ReferenceRun};
    use crate::records::topology::construction::DesignConstructionOperandRole;

    let mut bytes = Vec::new();
    let mut headers = Vec::new();
    let mut push = |bytes: &mut Vec<u8>, index| {
        if [100, 500, 600].contains(&index) && !headers.iter().any(|(seen, _)| *seen == index) {
            headers.push((index, u64::try_from(bytes.len()).unwrap()));
        }
        indexed_header(bytes, *b"777", index);
    };
    for index in before_recipe {
        push(&mut bytes, *index);
    }
    bytes.extend_from_slice(&16u32.to_le_bytes());
    let recipe_at = bytes.len();
    bytes.extend_from_slice(b"edge_recipe_data");
    for value in [-1i32, -1, 2, 0, -1, 1, -1, 7] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    for index in after_recipe {
        push(&mut bytes, *index);
    }
    let mut scope = DesignParameterScope::empty(
        &format!("{STREAM}:design-parameter-scope#50"),
        DesignFeatureKind::SurfaceUntrim,
        50,
    );
    scope
        .try_edit(|draft| {
            draft.reference_members = ReferenceRun::unlocated(vec![70, 90, 100]);
            draft.layout_fixture_references();
            draft.layout_fixture_tail();
        })
        .unwrap();
    let mut scopes = vec![scope];
    if let Some((_, at)) = headers.iter().find(|(index, _)| *index == 500) {
        let mut position = DesignParameterScope::empty(
            &format!("{STREAM}:design-parameter-scope#{at}"),
            DesignFeatureKind::native("Position"),
            500,
        );
        position
            .try_edit(|draft| {
                draft.byte_offset = *at;
                draft.reference_count_offset = at + 9;
                draft.reference_members = ReferenceRun::unlocated(Vec::new());
                draft.paired_byte_offset = draft.byte_offset + draft.frame_length;
                draft.layout_fixture_frame();
            })
            .unwrap();
        scopes.push(position);
    }
    let mut selection = group(50, 90);
    selection.scope_reference_ordinal = 1;
    selection.operand_role = DesignConstructionOperandRole::Other(DesignOperandRole::ROLE_0X9);
    selection
        .try_set_members(vec![Located {
            value: 100,
            offset: 1026,
        }])
        .unwrap();
    let headers: Vec<_> = headers
        .into_iter()
        .map(|(record_index, byte_offset)| DesignRecordHeader {
            id: format!("{STREAM}:design-record-header#{byte_offset}"),
            record_index,
            class_tag: "777".to_owned().try_into().unwrap(),
            byte_offset,
        })
        .collect();
    let recipe = ConstructionRecipe {
        id: format!("{STREAM}:construction-recipe#{recipe_at}"),
        byte_offset: u64::try_from(recipe_at).unwrap(),
        kind: ConstructionRecipeKind::Edge,
        design: None,
        recipe_index: 0,
        record_index: None,
    };
    let archive = crate::test_support::body_reference_tail_fixture::archive(&bytes, &[]);
    crate::test_support::with_decode_context(|ctx| {
        crate::test_support::zip_fixture::with_scan(&archive, |scan| {
            let mut losses = Vec::new();
            let operands = crate::design::decode::operands::edge_operands::decode_edge_operands(
                ctx,
                scan,
                &scopes,
                &[selection],
                (&headers, &[]),
                &[recipe],
                &mut losses,
            )
            .unwrap();
            let code = crate::loss::F3dLossCode::FeatureEdgeOperandIntervalAssumed.kind();
            assert!(losses.iter().all(|loss| loss.code == code));
            (
                operands.len(),
                losses.into_iter().map(|loss| loss.message).collect(),
            )
        })
    })
}

#[test]
fn a_terminal_member_past_a_position_without_references_reports_the_assumption() {
    let (operands, losses) = terminal_member(&[100, 100, 101, 500, 102, 103], &[120]);
    assert_eq!(operands, 1);
    let [loss] = losses.as_slice() else {
        panic!("one assumption: {losses:?}");
    };
    assert!(loss.starts_with("1 edge operand(s)"), "{loss}");
    assert!(loss.contains("DR-4471"), "{loss}");
    for (before, after, operands) in [
        // No Position lies between the records.
        (&[100, 100, 101, 102, 103][..], &[120][..], 1),
        // The Position is the next record.
        (&[100, 100, 101, 102, 103], &[500], 1),
        // The fixed record distance reads the operand without the limit.
        (&[100, 100, 101, 500, 102, 103], &[104], 1),
        // Another record ends the operand.
        (&[100, 100, 101, 600, 102, 103], &[120], 0),
    ] {
        assert_eq!(
            terminal_member(before, after),
            (operands, Vec::new()),
            "{before:?} {after:?}"
        );
    }
}
