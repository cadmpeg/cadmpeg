// SPDX-License-Identifier: Apache-2.0

use crate::design::decode::operands::face_sources::indexed_operand_headers;
use crate::test_support::indexed_header;
use cadmpeg_core::serde_erase::json;
use cadmpeg_f3d_native::records::decal::DesignRecordHeader;
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use cadmpeg_f3d_native::records::recipes::{ConstructionRecipe, ConstructionRecipeKind};
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup;
use cadmpeg_f3d_native::records::topology::extrude_selection::DesignOperandRole;

const STREAM: &str = "f3d:FusionAssetName[Active]/Design1/BulkStream.dat";

fn group(scope_record_index: u32, record_index: u32) -> DesignConstructionOperandGroup {
    let mut wire = crate::test_support::history::operand_group_wire(
        &format!("{STREAM}:group#{scope_record_index}-{record_index}"),
        scope_record_index,
        &[],
    );
    wire["record_index"] = cadmpeg_core::json!(record_index);
    wire["byte_offset"] = cadmpeg_core::json!(1000);
    wire["class_tag"] = cadmpeg_core::json!("332");
    wire["frame"]["member_count_offset"] = cadmpeg_core::json!(1021);
    wire["frame"]["opaque_index_offset"] = cadmpeg_core::json!(1072);
    wire["frame"]["opaque_scalar_offset"] = cadmpeg_core::json!(1076);
    wire["role"] = cadmpeg_core::json!(DesignOperandRole::ROLE_0X10.raw());
    wire["role_offset"] = cadmpeg_core::json!(1054);
    wire["paired_class_tag"] = cadmpeg_core::json!("259");
    wire["paired_byte_offset"] = cadmpeg_core::json!(1125);
    json::from_value(wire).unwrap()
}

#[test]
fn terminal_face_member_cannot_borrow_the_next_group_recipe_in_any_family() {
    use cadmpeg_f3d_native::records::identity::{Located, ReferenceRun};
    use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandRole;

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
        let mut scope = DesignParameterScope::try_empty(
            &format!("{STREAM}:design-parameter-scope#50"),
            kind,
            50,
        )
        .unwrap();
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
                        &indexed_operand_headers(&headers),
                        std::slice::from_ref(&recipe),
                        &[],
                    )
                    .unwrap()
                    .0;
                assert_eq!(
                    operands
                        .iter()
                        .map(cadmpeg_f3d_native::records::topology::face::DesignFaceOperand::record_index)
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
fn a_pattern_face_seed_group_member_is_a_face_operand() {
    use cadmpeg_f3d_native::records::identity::{Located, ReferenceRun};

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
    let mut scope = DesignParameterScope::try_empty(
        &format!("{STREAM}:design-parameter-scope#50"),
        DesignFeatureKind::RPattern,
        50,
    )
    .unwrap();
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
                    &indexed_operand_headers(std::slice::from_ref(&header)),
                    std::slice::from_ref(&recipe),
                    &[],
                )
                .unwrap()
                .0
                .iter()
                .map(cadmpeg_f3d_native::records::topology::face::DesignFaceOperand::record_index)
                .collect::<Vec<_>>()
            };
            assert_eq!(operands(1), [100]);
            assert_eq!(operands(4), [100]);
            assert!(operands(0).is_empty());
        });
    });
}

#[test]
fn face_operand_losses_follow_the_records_of_their_scopes() {
    use cadmpeg_f3d_native::records::identity::ReferenceRun;

    let mut bytes = Vec::new();
    let (mut scopes, mut headers, mut recipes) = (Vec::new(), Vec::new(), Vec::new());
    for ordinal in 0..8u32 {
        let member = 100 + 10 * ordinal;
        let start = u64::try_from(bytes.len()).unwrap();
        for index in [member, member, member + 1, member + 2, member + 3] {
            indexed_header(&mut bytes, *b"306", index);
        }
        bytes.extend_from_slice(&24u32.to_le_bytes());
        let recipe_at = bytes.len();
        bytes.extend_from_slice(b"bounded_face_recipe_data");
        bytes.resize(bytes.len() + 4 * 70_000, 0);
        indexed_header(&mut bytes, *b"306", member + 4);
        let mut scope = DesignParameterScope::try_empty(
            &format!("{STREAM}:design-parameter-scope#{}", 50 + ordinal),
            DesignFeatureKind::Shell,
            50 + ordinal,
        )
        .unwrap();
        scope
            .try_edit(|draft| {
                draft.reference_members = ReferenceRun::unlocated(vec![member]);
                draft.layout_fixture_references();
                draft.layout_fixture_tail();
            })
            .unwrap();
        scopes.push(scope);
        headers.push(DesignRecordHeader {
            id: format!("{STREAM}:design-record-header#{member}"),
            record_index: member,
            class_tag: "306".to_owned().try_into().unwrap(),
            byte_offset: start,
        });
        recipes.push(ConstructionRecipe {
            id: format!("{STREAM}:construction-recipe#{recipe_at}"),
            byte_offset: u64::try_from(recipe_at).unwrap(),
            kind: ConstructionRecipeKind::BoundedFace,
            design: None,
            recipe_index: 0,
            record_index: None,
        });
    }
    let archive = crate::test_support::body_reference_tail_fixture::archive(&bytes, &[]);
    crate::test_support::with_decode_context(|ctx| {
        crate::test_support::zip_fixture::with_scan(&archive, |scan| {
            let losses = crate::design::decode::operands::face_operands::decode_face_operands(
                ctx,
                scan,
                &scopes,
                &[],
                &indexed_operand_headers(&headers),
                &recipes,
                &[],
            )
            .unwrap()
            .1;
            let offsets = losses
                .iter()
                .map(|loss| json::to_value(&loss.provenance).unwrap()["offset"].as_u64())
                .collect::<Vec<_>>();
            assert_eq!(
                offsets,
                headers
                    .iter()
                    .map(|header| Some(header.byte_offset))
                    .collect::<Vec<_>>()
            );
        });
    });
}

#[test]
fn a_corner_member_has_an_id_in_the_stream_of_its_group() {
    use cadmpeg_f3d_native::records::identity::{Located, ReferenceRun};
    use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandRole;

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
    let mut scope = DesignParameterScope::try_empty(
        &format!("{STREAM}:design-parameter-scope#50"),
        DesignFeatureKind::Fillet,
        50,
    )
    .unwrap();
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
                &indexed_operand_headers(std::slice::from_ref(&header)),
                &[recipe],
                &mut Vec::new(),
            )
            .unwrap();
        let [corner] = operands.as_slice() else {
            panic!("one corner: {operands:?}");
        };
        assert_eq!(
            cadmpeg_f3d_native::ids::native_stream(&corner.id),
            Some(STREAM)
        );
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
            .resolution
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

fn terminal_member(before_recipe: &[u32], after_recipe: &[u32]) -> (usize, Vec<String>) {
    use cadmpeg_f3d_native::records::identity::{Located, ReferenceRun};
    use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandRole;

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
    let mut scope = DesignParameterScope::try_empty(
        &format!("{STREAM}:design-parameter-scope#50"),
        DesignFeatureKind::SurfaceUntrim,
        50,
    )
    .unwrap();
    scope
        .try_edit(|draft| {
            draft.reference_members = ReferenceRun::unlocated(vec![70, 90, 100]);
            draft.layout_fixture_references();
            draft.layout_fixture_tail();
        })
        .unwrap();
    let mut scopes = vec![scope];
    if let Some((_, at)) = headers.iter().find(|(index, _)| *index == 500) {
        let mut position = DesignParameterScope::try_empty(
            &format!("{STREAM}:design-parameter-scope#{at}"),
            DesignFeatureKind::native("Position"),
            500,
        )
        .unwrap();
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
                (&headers, &indexed_operand_headers(&headers), &[]),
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
        (&[100, 100, 101, 102, 103][..], &[120][..], 1),
        (&[100, 100, 101, 102, 103], &[500], 1),
        (&[100, 100, 101, 500, 102, 103], &[104], 1),
        (&[100, 100, 101, 600, 102, 103], &[120], 0),
    ] {
        assert_eq!(
            terminal_member(before, after),
            (operands, Vec::new()),
            "{before:?} {after:?}"
        );
    }
}

fn edge_members(kind: DesignFeatureKind, step: u32, prefix: &[u8]) -> Vec<(u32, u32, Vec<i32>)> {
    use cadmpeg_f3d_native::records::identity::{Located, ReferenceRun};
    use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandRole;
    use cadmpeg_f3d_native::records::topology::edge_identity::DesignEdgeOperand;

    let members = [100, 100 + step, 100 + 2 * step];
    let mut bytes = Vec::new();
    let mut headers = Vec::new();
    let mut recipes = Vec::new();
    for (ordinal, member) in members.into_iter().enumerate() {
        headers.push(DesignRecordHeader {
            id: format!("{STREAM}:design-record-header#{}", bytes.len()),
            record_index: member,
            class_tag: "777".to_owned().try_into().unwrap(),
            byte_offset: u64::try_from(bytes.len()).unwrap(),
        });
        for index in [member, member, member + 1, member + 2, member + 3] {
            indexed_header(&mut bytes, *b"777", index);
        }
        bytes.extend_from_slice(prefix);
        bytes.extend_from_slice(&16u32.to_le_bytes());
        recipes.push(ConstructionRecipe {
            id: format!("{STREAM}:construction-recipe#{}", bytes.len()),
            byte_offset: u64::try_from(bytes.len()).unwrap(),
            kind: ConstructionRecipeKind::Edge,
            design: None,
            recipe_index: 0,
            record_index: None,
        });
        bytes.extend_from_slice(b"edge_recipe_data");
        for value in edge_member_program(ordinal) {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
    }
    indexed_header(&mut bytes, *b"777", 900);
    let mut scope =
        DesignParameterScope::try_empty(&format!("{STREAM}:design-parameter-scope#50"), kind, 50)
            .unwrap();
    scope
        .try_edit(|draft| {
            draft.frame_length = 256;
            draft.paired_byte_offset = 256;
            draft.reference_members =
                ReferenceRun::unlocated([&[70, 90][..], &members[..]].concat());
            draft.layout_fixture_references();
            draft.layout_fixture_tail();
        })
        .unwrap();
    let mut selection = group(50, 90);
    selection.scope_reference_ordinal = 1;
    selection.operand_role = DesignConstructionOperandRole::Other(DesignOperandRole::BODIES_B);
    selection
        .try_set_members(
            members
                .into_iter()
                .zip([1026, 1037, 1048])
                .map(|(value, offset)| Located { value, offset })
                .collect(),
        )
        .unwrap();
    let archive = crate::test_support::body_reference_tail_fixture::archive(&bytes, &[]);
    crate::test_support::with_decode_context(|ctx| {
        crate::test_support::zip_fixture::with_scan(&archive, |scan| {
            let mut losses = Vec::new();
            let mut operands =
                crate::design::decode::operands::edge_operands::decode_edge_operands(
                    ctx,
                    scan,
                    std::slice::from_ref(&scope),
                    std::slice::from_ref(&selection),
                    (&headers, &indexed_operand_headers(&headers), &[]),
                    &recipes,
                    &mut losses,
                )
                .unwrap();
            assert!(losses.is_empty(), "{losses:?}");
            operands.sort_by_key(DesignEdgeOperand::record_index);
            operands
                .into_iter()
                .map(|operand| {
                    (
                        operand.record_index(),
                        operand.next_record_index,
                        operand.recipe_program,
                    )
                })
                .collect()
        })
    })
}

fn edge_member_program(ordinal: usize) -> Vec<i32> {
    vec![-1, -1, 2, 0, -1, 1, -1, i32::try_from(ordinal).unwrap()]
}

#[test]
fn an_edge_recipe_ends_at_the_header_after_its_record_whatever_index_that_has() {
    const NO_NAME: &[u8] = &[];
    let three_digit_name = [
        &3u32.to_le_bytes()[..],
        b"110",
        &0u32.to_le_bytes(),
        &1u32.to_le_bytes(),
    ]
    .concat();
    for kind in [
        DesignFeatureKind::Sweep,
        DesignFeatureKind::Pipe,
        DesignFeatureKind::Loft,
        DesignFeatureKind::PathPattern,
        DesignFeatureKind::Fillet,
        DesignFeatureKind::Chamfer,
    ] {
        for step in [4, 7] {
            for prefix in [NO_NAME, &three_digit_name[..]] {
                assert_eq!(
                    edge_members(kind.clone(), step, prefix),
                    [
                        (100, 100 + step, edge_member_program(0)),
                        (100 + step, 100 + 2 * step, edge_member_program(1)),
                        (100 + 2 * step, 900, edge_member_program(2)),
                    ],
                    "{kind:?} {step}"
                );
            }
        }
    }
}

#[test]
fn an_edge_member_takes_no_recipe_of_a_later_record() {
    let mut own_header = Vec::new();
    indexed_header(&mut own_header, *b"777", 640);
    let operands = edge_members(DesignFeatureKind::Pipe, 7, &own_header);
    assert_eq!(operands, [(114, 900, edge_member_program(2))]);
}
