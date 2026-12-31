// SPDX-License-Identifier: Apache-2.0
use super::*;
use cadmpeg_core::decode::{DecodeArena, DecodePolicy};
use cadmpeg_core::serde_erase::json;

use crate::test_support::scene::override_row as encoded;

fn decode(bytes: &[u8]) -> (Vec<DisplayPose>, Vec<LossNote>) {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, view) = DecodeContext::from_root_bytes(bytes, &arena, &policy).unwrap();
    let mut losses = Vec::new();
    let rows = read(&ctx, view, "world", &mut losses).unwrap();
    (rows, losses)
}

#[test]
fn scene_refusals_are_counted_once_per_stream_and_later_rows_survive() {
    let mut truncated = encoded(&[3, 17]);
    truncated.pop();
    let (rows, losses) = decode(&truncated);
    assert!(rows.is_empty());
    assert_eq!(losses.len(), 1);
    assert_eq!(losses[0].code, F3dLossCode::SceneOverrideRefused.kind());
    assert!(losses[0]
        .message
        .contains("1 display override candidate(s)"));
    let mut invalid = encoded(&[3]);
    invalid.extend(encoded(&[3, 17, 23]));
    invalid.extend(encoded(&[3, 17]));
    let (rows, losses) = decode(&invalid);
    assert_eq!(rows.len(), 1);
    assert_eq!(losses.len(), 1);
    assert!(losses[0]
        .message
        .contains("2 display override candidate(s)"));
}

#[test]
fn scene_rejects_wrong_prologue_markers_counts_indices_and_nonrigid_matrices() {
    let original = encoded(&[3, 17]);
    let matrix = COUNTED_NAME.len() + 5;
    let path_count = original.len() - 28;
    let mut cases = Vec::new();
    for offset in [COUNTED_NAME.len(), matrix + 64, matrix + 65] {
        let mut bytes = original.clone();
        bytes[offset] = 7;
        cases.push(bytes);
    }
    for count in [1, 3, 1024, u32::MAX] {
        let mut bytes = original.clone();
        bytes[path_count..path_count + 4].copy_from_slice(&count.to_le_bytes());
        cases.push(bytes);
    }
    for (slot, value) in [
        (0, f32::NAN),
        (0, f32::INFINITY),
        (0, 2.),
        (0, -1.),
        (3, 1.),
        (15, 0.),
    ] {
        let mut bytes = original.clone();
        bytes[matrix + slot * 4..matrix + slot * 4 + 4].copy_from_slice(&value.to_le_bytes());
        cases.push(bytes);
    }
    let mut oversized = original.clone();
    oversized[path_count + 4] = 1;
    cases.push(oversized);
    for bytes in cases {
        let (rows, losses) = decode(&bytes);
        assert!(rows.is_empty());
        assert_eq!(losses.len(), 1);
    }
}

fn record(name: &str) -> String {
    format!("f3d:test:record#{name}")
}

fn occurrence(id: &str, reference: Option<&str>) -> cadmpeg_ir::products::Occurrence {
    let mut occurrence = cadmpeg_ir::products::Occurrence::new(
        cadmpeg_ir::ids::OccurrenceId::mint(id).unwrap(),
        cadmpeg_ir::ids::ProductDefinitionId::mint("f3d:test:definition#1").unwrap(),
        Some(cadmpeg_ir::transform::Transform::identity()),
    );
    occurrence.native_ref = reference
        .map(record)
        .and_then(cadmpeg_ir::native::native_record_id);
    occurrence
}

fn place(ir: &mut cadmpeg_ir::CadIr, parents: &[Option<usize>]) {
    ir.model.product_definitions = crate::tree::owned_by(&mut ir.model.occurrences, parents);
}

#[track_caller]
fn bind_rows(
    ctx: &DecodeContext<'_>,
    ir: &mut cadmpeg_ir::CadIr,
    sources: &Sources,
    rows: &[DisplayPose],
    losses: &mut Vec<LossNote>,
) -> Vec<DisplayPose> {
    ir.native
        .namespace_any_mut(cadmpeg_ir::codec_id!("f3d"))
        .set_arena(ctx, "display_poses", rows)
        .unwrap();
    bind(
        ctx,
        cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
        ir,
        sources,
        &BTreeMap::new(),
        losses,
    )
    .unwrap();
    cadmpeg_f3d_native::native::load_display_poses(ctx, ir.native.namespace_any("f3d").unwrap())
        .unwrap()
}

#[test]
fn scene_binding_is_exact_and_preserves_all_three_states() {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let mut ir = cadmpeg_ir::CadIr::empty();
    ir.model.occurrences = vec![
        occurrence("f3d:test:occurrence#root", None),
        occurrence("f3d:test:occurrence#a", Some("a")),
        occurrence("f3d:test:occurrence#child", Some("child")),
        occurrence("f3d:test:occurrence#duplicate", Some("a")),
    ];
    place(&mut ir, &[None, Some(0), Some(1), Some(0)]);
    let sources = Sources::from([(record("a"), [3, 17]), (record("child"), [23, 29])]);
    let mut losses = Vec::new();
    let mut rows = Vec::new();
    for (ordinal, path) in [
        &[3, 17][..],
        &[3, 17, 23, 29],
        &[3, 17, 23, 31],
        &[5, 17, 23, 29],
    ]
    .into_iter()
    .enumerate()
    {
        let mut found = read(
            &ctx,
            View::over_retained(&encoded(path)),
            "world",
            &mut losses,
        )
        .unwrap();
        found[0].id = format!("f3d:test:pose#{ordinal}");
        rows.extend(found);
    }
    let unchanged = ir.model.occurrences.clone();
    let rows = bind_rows(&ctx, &mut ir, &sources, &rows, &mut losses);
    assert_eq!(rows[0].binding, SceneBinding::Ambiguous {});
    assert_eq!(
        rows[1].binding,
        SceneBinding::Bound {
            occurrence: OccurrenceId::mint("f3d:test:occurrence#child").unwrap()
        }
    );
    assert_eq!(rows[2].binding, SceneBinding::Unbound {});
    assert_eq!(rows[3].binding, SceneBinding::Unbound {});
    assert_eq!(losses.len(), 2);
    assert!(losses
        .iter()
        .any(|loss| loss.code == F3dLossCode::SceneOverrideUnbound.kind()));
    assert!(losses
        .iter()
        .any(|loss| loss.code == F3dLossCode::SceneOverrideAmbiguous.kind()));
    assert!(losses
        .iter()
        .any(|loss| loss.message.starts_with("2 display override")));
    assert_eq!(ir.model.occurrences, unchanged);
    for binding in [SceneBinding::Ambiguous {}, SceneBinding::Unbound {}] {
        assert!(json::to_value(binding).unwrap().get("occurrence").is_none());
    }
    assert!(json::from_value::<SceneBinding>(
        cadmpeg_core::json!({"state":"ambiguous","occurrence":"f3d:test:occurrence#a"})
    )
    .is_err());
}

#[test]
fn scene_column_major_rotation_has_a_positive_control() {
    let mut bytes = encoded(&[3, 17]);
    let matrix = COUNTED_NAME.len() + 5;
    for (slot, value) in [(0, 0_f32), (1, 1.), (4, -1.), (5, 0.)] {
        bytes[matrix + slot * 4..matrix + slot * 4 + 4].copy_from_slice(&value.to_le_bytes());
    }
    let (rows, losses) = decode(&bytes);
    assert!(losses.is_empty());
    assert_eq!(
        rows[0].transform.0,
        [
            [0., -1., 0., 20.],
            [1., 0., 0., 30.],
            [0., 0., 1., 40.],
            [0., 0., 0., 1.]
        ]
    );
}

#[test]
fn scene_inserted_synthetic_root_leaves_placement_path_to_holder_and_child_uses_member_definition()
{
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let mut ir = cadmpeg_ir::CadIr::empty();
    ir.model.occurrences = vec![
        occurrence("f3d:test:occurrence#holder", Some("xref")),
        occurrence("f3d:test:occurrence#member", None),
        occurrence("f3d:test:occurrence#child", Some("carrier")),
    ];
    place(&mut ir, &[None, Some(0), Some(1)]);
    let sources = Sources::from([(record("xref"), [3, 4533]), (record("carrier"), [5, 991])]);
    let mut world = encoded(&[3, 4533]);
    world.extend(encoded(&[3, 4533, 5, 991]));
    let (rows, _) = decode(&world);
    let mut losses = Vec::new();
    let rows = bind_rows(&ctx, &mut ir, &sources, &rows, &mut losses);
    assert_eq!(
        rows[0].binding,
        SceneBinding::Bound {
            occurrence: OccurrenceId::mint("f3d:test:occurrence#holder").unwrap()
        }
    );
    assert_eq!(
        rows[1].binding,
        SceneBinding::Bound {
            occurrence: OccurrenceId::mint("f3d:test:occurrence#child").unwrap()
        }
    );
    assert!(losses.is_empty());
}

#[test]
fn scene_pointer_text_checks_hexadecimal_forms_and_code_unit_bound() {
    for (pointer, admitted) in [
        ("aBc012".to_owned(), true),
        ("0xABCDEF".to_owned(), true),
        ("f".repeat(128), true),
        (String::new(), false),
        ("0x".to_owned(), false),
        ("g".to_owned(), false),
        ("0XABC".to_owned(), false),
        ("f".repeat(129), false),
    ] {
        let mut bytes = encoded(&[]);
        bytes.truncate(prefix::LEN);
        bytes.extend(u32::try_from(pointer.len()).unwrap().to_le_bytes());
        for unit in pointer.encode_utf16() {
            bytes.extend(unit.to_le_bytes());
        }
        bytes.extend(2_u32.to_le_bytes());
        for index in [3_u64, 17] {
            bytes.extend(0_u32.to_be_bytes());
            bytes.extend(index.to_be_bytes());
        }
        let (rows, losses) = decode(&bytes);
        assert_eq!(rows.len(), usize::from(admitted));
        assert_eq!(losses.len(), usize::from(!admitted));
    }
}

#[test]
fn scene_fully_tagged_paths_bind_through_complete_occurrence_chains() {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let mut ir = cadmpeg_ir::CadIr::empty();
    ir.model.occurrences = vec![
        occurrence("f3d:test:occurrence#parent", Some("parent")),
        occurrence("f3d:test:occurrence#child", Some("child")),
    ];
    place(&mut ir, &[None, Some(0)]);
    let sources = Sources::from([(record("parent"), [3, 17]), (record("child"), [23, 29])]);
    let mut world = crate::test_support::scene::override_row_tagged(&[3, 17], 0);
    world.extend(crate::test_support::scene::override_row_tagged(
        &[3, 17, 23, 29],
        0,
    ));
    world.extend(crate::test_support::scene::override_row_tagged(
        &[5, 17, 23, 29],
        0,
    ));
    let (rows, mut losses) = decode(&world);
    assert!(losses.is_empty());
    assert_eq!(rows.len(), 3);
    assert!(rows.iter().all(|row| row.tagged_from == Some(0)));
    let unchanged = ir.model.occurrences.clone();
    let rows = bind_rows(&ctx, &mut ir, &sources, &rows, &mut losses);
    for (row, occurrence) in rows.iter().zip(&unchanged) {
        assert_eq!(
            row.binding,
            SceneBinding::Bound {
                occurrence: occurrence.id.clone()
            }
        );
    }
    assert_eq!(rows[2].binding, SceneBinding::Unbound {});
    assert_eq!(losses.len(), 1);
    assert_eq!(losses[0].code, F3dLossCode::SceneOverrideUnbound.kind());
    assert!(validate(&rows, &ir.model).is_empty());
    assert_eq!(ir.model.occurrences, unchanged);
}

#[test]
fn scene_rows_inside_an_unread_document_have_their_own_loss() {
    use cadmpeg_ir::products::Storage;
    use cadmpeg_ir::ExternalDocument;

    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let mut ir = cadmpeg_ir::CadIr::empty();
    ir.model.occurrences = vec![
        occurrence("f3d:test:occurrence#link", Some("link")),
        occurrence("f3d:test:occurrence#local", Some("local")),
        occurrence("f3d:test:occurrence#twin-a", Some("twin-a")),
        occurrence("f3d:test:occurrence#twin-b", Some("twin-b")),
    ];
    place(&mut ir, &[None, None, None, None]);
    for index in [0, 2, 3] {
        let prototype = ir.model.occurrences[index].prototype.clone();
        ir.model
            .product_definitions
            .iter_mut()
            .find(|definition| definition.id == prototype)
            .unwrap()
            .storage = Storage::External(ExternalDocument::default());
    }
    let sources = Sources::from([
        (record("link"), [3, 17]),
        (record("local"), [3, 19]),
        (record("twin-a"), [3, 21]),
        (record("twin-b"), [3, 21]),
    ]);
    let mut world = encoded(&[3, 17, 3, 29]);
    world.extend(encoded(&[3, 17, 3, 29, 3, 31]));
    world.extend(encoded(&[3, 19, 3, 29]));
    world.extend(encoded(&[3, 21, 3, 29]));
    world.extend(encoded(&[3, 23, 3, 29]));
    world.extend(crate::test_support::scene::override_row_tagged(
        &[3, 17, 3, 29],
        2,
    ));
    let (rows, mut losses) = decode(&world);
    assert_eq!(rows.len(), 6);
    ir.native
        .namespace_any_mut(cadmpeg_ir::codec_id!("f3d"))
        .set_arena(&ctx, "display_poses", &rows)
        .unwrap();
    bind(
        &ctx,
        cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
        &mut ir,
        &sources,
        &BTreeMap::new(),
        &mut losses,
    )
    .unwrap();
    let rows: Vec<DisplayPose> = cadmpeg_f3d_native::native::load_display_poses(
        &ctx,
        ir.native.namespace_any("f3d").unwrap(),
    )
    .unwrap();
    assert!(rows
        .iter()
        .all(|row| row.binding == SceneBinding::Unbound {}));
    assert_eq!(losses.len(), 2);
    assert_eq!(losses[0].code, F3dLossCode::SceneOverrideUnbound.kind());
    assert!(losses[0].message.starts_with("4 display override"));
    assert_eq!(
        losses[1].code,
        F3dLossCode::SceneOverrideDocumentUnread.kind()
    );
    assert!(losses[1].message.starts_with("2 display override"));
}

#[test]
fn scene_shared_definition_paths_keep_each_insertion_and_original_occurrence() {
    for tagged_from in [0, 4] {
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        let mut ir = cadmpeg_ir::CadIr::empty();
        ir.model.occurrences = vec![
            occurrence("f3d:test:occurrence#first", Some("first")),
            occurrence("f3d:test:occurrence#second", Some("second")),
            occurrence("f3d:test:occurrence#child", Some("child")),
        ];
        place(&mut ir, &[None, None, Some(0)]);
        ir.model.occurrences[1].prototype = ir.model.occurrences[0].prototype.clone();
        let unchanged = ir.model.occurrences.clone();
        let definitions = ir.model.product_definitions.clone();
        let sources = Sources::from([
            (record("first"), [3, 17]),
            (record("second"), [3, 19]),
            (record("child"), [23, 29]),
        ]);
        let mut world =
            crate::test_support::scene::override_row_tagged(&[3, 17, 23, 29], tagged_from);
        let mut second =
            crate::test_support::scene::override_row_tagged(&[3, 19, 23, 29], tagged_from);
        let translation = COUNTED_NAME.len() + 5 + 12 * std::mem::size_of::<f32>();
        second[translation..translation + std::mem::size_of::<f32>()]
            .copy_from_slice(&(-2.0_f32).to_le_bytes());
        world.extend(second);
        let (rows, mut losses) = decode(&world);
        assert_eq!(rows.len(), 2);
        let rows = bind_rows(&ctx, &mut ir, &sources, &rows, &mut losses);
        assert!(losses.is_empty());
        for row in &rows {
            assert_eq!(
                row.binding,
                SceneBinding::Bound {
                    occurrence: unchanged[2].id.clone()
                }
            );
        }
        assert_eq!(rows[0].path.0, [3, 17, 23, 29]);
        assert_eq!(rows[1].path.0, [3, 19, 23, 29]);
        assert_eq!(rows[0].transform.0[0][3], 20.0);
        assert_eq!(rows[1].transform.0[0][3], -20.0);
        assert!(validate(&rows, &ir.model).is_empty());
        assert_eq!(ir.model.occurrences, unchanged);
        assert_eq!(ir.model.product_definitions, definitions);
    }
}

#[test]
fn scene_carrierless_children_leave_their_insertion_path_to_the_insertion() {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let mut ir = cadmpeg_ir::CadIr::empty();
    ir.model.occurrences = vec![
        occurrence("f3d:test:occurrence#first", Some("first")),
        occurrence("f3d:test:occurrence#second", Some("second")),
        occurrence("f3d:test:occurrence#frame", None),
        occurrence("f3d:test:occurrence#child", Some("child")),
    ];
    place(&mut ir, &[None, None, Some(0), Some(0)]);
    ir.model.occurrences[1].prototype = ir.model.occurrences[0].prototype.clone();
    let sources = Sources::from([
        (record("first"), [3, 17]),
        (record("second"), [3, 19]),
        (record("child"), [23, 29]),
    ]);
    let mut world = crate::test_support::scene::override_row_tagged(&[3, 17], 0);
    world.extend(crate::test_support::scene::override_row_tagged(&[3, 19], 0));
    world.extend(crate::test_support::scene::override_row_tagged(
        &[3, 19, 23, 29],
        0,
    ));
    let (rows, mut losses) = decode(&world);
    assert_eq!(rows.len(), 3);
    let unchanged = ir.model.occurrences.clone();
    let rows = bind_rows(&ctx, &mut ir, &sources, &rows, &mut losses);
    assert!(losses.is_empty());
    let bound = |index: usize| SceneBinding::Bound {
        occurrence: unchanged[index].id.clone(),
    };
    assert_eq!(rows[0].binding, bound(0));
    assert_eq!(rows[1].binding, bound(1));
    assert_eq!(rows[2].binding, bound(3));
    assert!(validate(&rows, &ir.model).is_empty());
}

#[test]
fn scene_expansion_refusal_binds_children_listed_per_placement() {
    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::default();
    policy.limits.max_entities = 2;
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let mut ir = cadmpeg_ir::CadIr::empty();
    ir.model.occurrences = vec![
        occurrence("f3d:test:occurrence#first", Some("first")),
        occurrence("f3d:test:occurrence#second", Some("second")),
        occurrence("f3d:test:occurrence#first:child", Some("first-child")),
        occurrence("f3d:test:occurrence#second:child", Some("second-child")),
    ];
    place(&mut ir, &[None, None, Some(0), Some(1)]);
    let shared = ir.model.occurrences[0].prototype.clone();
    let other = ir.model.occurrences[1].prototype.clone();
    ir.model.occurrences[1].prototype = shared.clone();
    let moved = ir
        .model
        .product_definitions
        .iter_mut()
        .find(|definition| definition.id == other)
        .map(|definition| std::mem::take(&mut definition.occurrences))
        .unwrap();
    ir.model
        .product_definitions
        .iter_mut()
        .find(|definition| definition.id == shared)
        .unwrap()
        .occurrences
        .extend(moved);
    let occurrences = ir.model.occurrences.clone();
    let sources = Sources::from([
        (record("first"), [3, 17]),
        (record("second"), [3, 19]),
        (record("first-child"), [23, 29]),
        (record("second-child"), [23, 31]),
    ]);
    let mut world = encoded(&[3, 17, 23, 29]);
    world.extend(encoded(&[3, 19, 23, 31]));
    let (rows, mut losses) = decode(&world);
    let rows = bind_rows(&ctx, &mut ir, &sources, &rows, &mut losses);
    for (row, occurrence) in rows.iter().zip(&occurrences[2..]) {
        assert_eq!(
            row.binding,
            SceneBinding::Bound {
                occurrence: occurrence.id.clone()
            }
        );
    }
    assert_eq!(
        losses.iter().map(|loss| &loss.code).collect::<Vec<_>>(),
        [&F3dLossCode::LocalOccurrenceExpansionLimit.kind()]
    );
}

#[test]
fn an_instance_cycle_binds_the_unexpanded_tree_and_is_charged() {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let mut ir = cadmpeg_ir::CadIr::empty();
    ir.model.occurrences = vec![
        occurrence("f3d:test:occurrence#outer", Some("outer")),
        occurrence("f3d:test:occurrence#inner", Some("inner")),
    ];
    place(&mut ir, &[None, Some(0)]);
    ir.model.occurrences[1].prototype = ir.model.occurrences[0].prototype.clone();
    let outer = ir.model.occurrences[0].id.clone();
    let sources = Sources::from([(record("outer"), [3, 17]), (record("inner"), [23, 29])]);
    let (rows, mut losses) = decode(&encoded(&[3, 17]));
    let rows = bind_rows(&ctx, &mut ir, &sources, &rows, &mut losses);
    assert_eq!(rows[0].binding, SceneBinding::Bound { occurrence: outer });
    assert_eq!(
        losses.iter().map(|loss| &loss.code).collect::<Vec<_>>(),
        [&F3dLossCode::LocalOccurrenceOwnerCycle.kind()]
    );
}
