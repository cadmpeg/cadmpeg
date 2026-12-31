// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::indexing_slicing)]

mod recorded_container;

use std::collections::BTreeSet;

use super::*;
use crate::loss::F3dLossCode;
use crate::test_support::local_reference;
use crate::xref_compose::operation_pose::{bind, project, RootComponent};
use cadmpeg_ir::products::Occurrence;

fn table_head(prefix: usize, path: &[u64]) -> Vec<u8> {
    let mut body = 3_u32.to_le_bytes().to_vec();
    body.extend(b"318");
    body.extend(20_u64.to_le_bytes());
    body.extend(0_u32.to_le_bytes());
    body.extend(std::iter::repeat_n(0, prefix));
    body.extend(0_u32.to_le_bytes());
    body.extend(u32::try_from(path.len()).unwrap().to_le_bytes());
    for placement in path {
        body.extend(local_reference(*placement));
    }
    body
}

fn frame(prefix: usize, explicit: bool) -> Vec<u8> {
    let mut body = table_head(prefix, &[10]);
    body.extend(local_reference(3));
    body.extend(0_u32.to_le_bytes());
    body.extend(1_u32.to_le_bytes());
    body.extend([1, 0]);
    body.extend(local_reference(30));
    body.push(u8::from(!explicit));
    if explicit {
        let mut matrix = IDENTITY_ROWS;
        matrix[0][3] = 1.0;
        for value in matrix.into_iter().flatten() {
            body.extend(value.to_le_bytes());
        }
    }
    body
}

fn path_ordinal_frame(path: &[u64], count: u32, ordinals: &[u32]) -> Vec<u8> {
    let mut body = table_head(6, path);
    body.push(2);
    body.extend(count.to_le_bytes());
    for ordinal in ordinals {
        body.extend(ordinal.to_le_bytes());
    }
    body.extend(local_reference(3));
    body.extend(1_u32.to_le_bytes());
    body.extend(2_u32.to_le_bytes());
    body.extend([1, 0]);
    body.extend(local_reference(30));
    body.push(1);
    body.extend([0, 0]);
    body.extend(local_reference(31));
    body.push(0);
    let mut matrix = IDENTITY_ROWS;
    matrix[1][3] = 2.5;
    for value in matrix.into_iter().flatten() {
        body.extend(value.to_le_bytes());
    }
    body
}

fn cross_segment_reference() -> Vec<u8> {
    let mut reference = vec![1];
    reference.extend(8_u64.to_le_bytes());
    reference.extend([0, 1]);
    reference.extend(1_u32.to_le_bytes());
    reference
}

fn reference() -> XrefReference {
    crate::test_support::placed_xref_reference(0, "f3d:Design/BulkStream.dat", 10)
}

fn model() -> (cadmpeg_ir::CadIr, BTreeMap<String, OperationPose>) {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let reference = reference();
    let key = reference.id.clone();
    let mut ir = cadmpeg_ir::CadIr::empty();
    ir.native
        .namespace_any_mut(cadmpeg_ir::codec_id!("f3d"))
        .set_arena(&ctx, "xref_references", &[reference])
        .unwrap();
    for i in 0..2 {
        ir.model.occurrences.push(Occurrence {
            native_ref: cadmpeg_ir::native::native_record_id(key.clone()),
            ..Occurrence::new(
                format!("f3d:model:occurrence#{i}").try_into().unwrap(),
                "f3d:model:definition#test".to_owned().try_into().unwrap(),
                Some(Transform::identity()),
            )
        });
    }
    let body = frame(6, true);
    let matrix = parse(&body).unwrap().matrix;
    (
        ir,
        BTreeMap::from([(
            key,
            OperationPose {
                matrix,
                frame: body,
                carrier: 20,
                source_root_record_index: 3,
                outer_record_index: None,
                path_record_indices: vec![10],
                path_ordinal: None,
                table_version: Some(1),
                record: None,
                overruled: false,
                container_unconfirmed: false,
            },
        )]),
    )
}

#[test]
fn operation_pose_updates_every_instance_of_one_definition() {
    let (mut ir, poses) = model();
    let mut losses = Vec::new();
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    assert_eq!(
        project(&ctx, &mut ir, &poses, &BTreeSet::new(), &mut losses).unwrap(),
        2
    );
    for occurrence in &ir.model.occurrences {
        assert_eq!(occurrence.transform.unwrap().rows()[0][3], 10.0);
    }
    assert!(losses
        .iter()
        .any(|loss| loss.code == F3dLossCode::OperationPoseApplied.kind()));
    let refs = cadmpeg_f3d_native::native::load_xref_references_raw(
        ir.native.namespace_any("f3d").unwrap(),
    )
    .unwrap();
    assert!(reference_matches(&refs[0]));
    assert!(refs[0].current_pose.is_none());
    assert!(refs[0].operation_pose.is_some());
}

#[test]
fn an_applied_table_with_a_one_reference_path_charges_no_frame_loss() {
    for path_ordinal in [None, Some(7)] {
        let (mut ir, mut poses) = model();
        for pose in poses.values_mut() {
            pose.path_ordinal = path_ordinal;
        }
        let mut losses = Vec::new();
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        project(&ctx, &mut ir, &poses, &BTreeSet::new(), &mut losses).unwrap();
        assert!(losses
            .iter()
            .any(|loss| loss.code == F3dLossCode::OperationPoseApplied.kind()));
        assert!(
            losses
                .iter()
                .all(|loss| loss.code != F3dLossCode::OperationPoseFrameAssumed.kind()),
            "{path_ordinal:?}"
        );
    }
}

#[test]
fn applied_version_2_or_3_table_charges_the_version_loss() {
    for (version, charged) in [
        (None, false),
        (Some(0), false),
        (Some(1), false),
        (Some(2), true),
        (Some(3), true),
        (Some(4), false),
    ] {
        let (mut ir, mut poses) = model();
        for pose in poses.values_mut() {
            pose.table_version = version;
        }
        let mut losses = Vec::new();
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        project(&ctx, &mut ir, &poses, &BTreeSet::new(), &mut losses).unwrap();
        assert_eq!(
            losses
                .iter()
                .any(|loss| loss.code == F3dLossCode::OperationPoseVersionAssumed.kind()),
            charged,
            "{version:?}"
        );
    }
}

#[test]
fn operation_pose_conflict_keeps_every_instance_native() {
    let (mut ir, poses) = model();
    let before = ir.model.occurrences.clone();
    let protected = BTreeSet::from([ir.model.occurrences[0].id.clone()]);
    let mut losses = Vec::new();
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    assert_eq!(
        project(&ctx, &mut ir, &poses, &protected, &mut losses).unwrap(),
        0
    );
    assert_eq!(ir.model.occurrences, before);
    assert!(losses
        .iter()
        .any(|loss| loss.code == F3dLossCode::OperationPoseDisagrees.kind()));
    ir.model.occurrences.clear();
    losses.clear();
    project(&ctx, &mut ir, &poses, &BTreeSet::new(), &mut losses).unwrap();
    assert!(losses
        .iter()
        .any(|loss| loss.code == F3dLossCode::OperationPoseNative.kind()));
}

#[test]
fn operation_pose_cannot_move_a_carrier_selected_descendant() {
    let (mut ir, poses) = model();
    let mut child = ir.model.occurrences[0].clone();
    child.id = "f3d:model:occurrence#selected-child".try_into().unwrap();
    child.native_ref = None;
    let protected = BTreeSet::from([child.id.clone()]);
    ir.model.occurrences.push(child);
    let mut occurrences = ir.model.occurrences.clone();
    ir.model.product_definitions = crate::tree::owned_by(&mut occurrences, &[None, None, Some(0)]);
    ir.model.occurrences = occurrences;
    let before = ir.model.occurrences.clone();
    let mut losses = Vec::new();
    project(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &mut ir,
        &poses,
        &protected,
        &mut losses,
    )
    .unwrap();
    assert_eq!(ir.model.occurrences, before);
    assert!(losses
        .iter()
        .any(|loss| loss.code == F3dLossCode::OperationPoseDisagrees.kind()));
}

#[test]
fn a_superseded_own_path_admits_only_the_table_of_the_present_chain() {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let token = cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec);
    let stream = "Design/BulkStream.dat";
    let mut own_rows = IDENTITY_ROWS;
    own_rows[0][3] = 6.0;
    let below = Some(12);
    for (chains, alone, holder, stated, posed, path, applies) in [
        (&[][..], false, below, None, false, &[10][..], false),
        (&[13], false, below, None, false, &[10], false),
        (&[13], false, below, None, false, &[12, 10], true),
        (&[12], false, below, None, false, &[12, 10], false),
        (&[12], false, below, None, false, &[10], false),
        (&[], true, below, None, false, &[10], false),
        (&[], true, below, None, false, &[12, 10], true),
        (&[], true, None, Some(50), false, &[10], false),
        (&[12], false, None, Some(50), true, &[10], true),
        (&[12], false, None, Some(51), true, &[10], false),
        (&[12], false, None, None, true, &[10], false),
        (&[12], true, None, None, false, &[10], true),
        (&[12], true, None, None, true, &[10], true),
        (&[12, 13], false, None, Some(51), false, &[10], true),
    ] {
        let case = format!("{chains:?} {alone} {holder:?} {stated:?} {posed} {path:?}");
        let (mut ir, _) = model();
        ir.model.occurrences.truncate(1);
        let mut inner = reference();
        inner.placement_source.as_mut().unwrap().owner =
            stated.map(|target| cadmpeg_f3d_native::records::xref::XrefLocalOwner {
                target,
                type_guid: None,
            });
        inner.owned_poses = chains
            .iter()
            .map(|&owner| {
                crate::test_support::own_path_fixture::own_pose(
                    40,
                    "role",
                    10,
                    &[owner, 10],
                    own_rows,
                )
            })
            .collect();
        inner.current_pose = alone.then(|| cadmpeg_f3d_native::records::xref::XrefCurrentPose {
            carrier_record_index: 41,
            frame_bytes: Vec::new().into(),
            transform: None,
            last_operation_record_index: None,
            superseded: false,
        });
        let mut records = vec![inner];
        if let Some(record) = holder {
            let mut outer = reference();
            outer.id = "f3d:xref:reference#1-occurrence-0".into();
            outer
                .placement_source
                .as_mut()
                .unwrap()
                .carrier_record_index = record;
            let mut occurrence = ir.model.occurrences[0].clone();
            occurrence.id = "f3d:model:occurrence#outer".try_into().unwrap();
            occurrence.native_ref = cadmpeg_ir::native::native_record_id(&outer.id);
            ir.model.occurrences.push(occurrence);
            records.push(outer);
        }
        let parents = [holder.map(|_| 1), None];
        ir.model.product_definitions =
            crate::tree::owned_by(&mut ir.model.occurrences, &parents[..records.len()]);
        if posed {
            ir.model.occurrences[0].transform =
                Some(crate::design::components::neutral_transform(own_rows).unwrap());
        }
        ir.native
            .namespace_any_mut(cadmpeg_ir::codec_id!("f3d"))
            .set_arena(&ctx, "xref_references", &records)
            .unwrap();
        let ordinals = (1..).take(path.len()).collect::<Vec<u32>>();
        let body = path_ordinal_frame(path, u32::try_from(path.len()).unwrap(), &ordinals);
        let mut table = OperationTables::default();
        register(&ctx, &mut table, stream, &body, Some(4)).unwrap();
        assert_eq!(table.native.count(), 0, "{case}");
        let roots = BTreeMap::from([(
            cadmpeg_f3d_native::ids::native_scope(stream),
            RootComponent {
                record: 3,
                entity: 50,
            },
        )]);
        let mut losses = Vec::new();
        let namespace = ir.native.own(token).unwrap();
        let bound = bind(
            &ctx,
            namespace,
            &ir.model,
            table,
            &roots,
            (&[], &BTreeMap::new()),
            &mut losses,
        )
        .unwrap();
        assert_eq!(bound.contains_key(&records[0].id), applies, "{case}");
        let codes = losses.iter().map(|loss| &loss.code).collect::<Vec<_>>();
        let refused = if holder.is_some() && path == [10] {
            F3dLossCode::OperationPoseSuperseded.kind()
        } else {
            F3dLossCode::OperationPoseNative.kind()
        };
        assert_eq!(
            codes,
            if applies { Vec::new() } else { vec![&refused] },
            "{case}"
        );
    }
}

#[test]
fn operation_pose_does_not_claim_a_solved_world_pose() {
    let (mut ir, poses) = model();
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    project(&ctx, &mut ir, &poses, &BTreeSet::new(), &mut Vec::new()).unwrap();
    let mut refs = cadmpeg_f3d_native::native::load_xref_references_raw(
        ir.native.namespace_any("f3d").unwrap(),
    )
    .unwrap();
    let definition = refs[0].operation_pose.clone().unwrap();
    assert!(refs[0].current_pose.is_none());
    assert!(reference_matches(&refs[0]));
    refs[0].current_pose = Some(cadmpeg_f3d_native::records::xref::XrefCurrentPose {
        carrier_record_index: definition.carrier_record_index,
        frame_bytes: definition.frame_bytes,
        transform: definition.transform,
        last_operation_record_index: None,
        superseded: false,
    });
    assert!(!crate::xref::current_pose_matches(&refs[0]));
}

#[test]
fn operation_pose_conflict_preserves_an_independent_sibling_pose() {
    let (mut ir, mut poses) = model();
    let mut sibling = ir.model.occurrences[0].clone();
    sibling.id = "f3d:model:occurrence#sibling".try_into().unwrap();
    let key = "f3d:xref:reference#1-occurrence-0".to_owned();
    sibling.native_ref = cadmpeg_ir::native::native_record_id(key.clone());
    ir.model.occurrences.push(sibling);
    let pose = poses.values().next().unwrap().clone();
    poses.insert(key.clone(), pose);
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let mut refs = cadmpeg_f3d_native::native::load_xref_references_raw(
        ir.native.namespace_any("f3d").unwrap(),
    )
    .unwrap();
    let mut reference = refs[0].clone();
    reference.id = key;
    refs.push(reference);
    crate::test_support::native_fixture::update_f3d_native(&mut ir, |native| {
        native.xref_references = refs;
    });
    let protected = BTreeSet::from([ir.model.occurrences[0].id.clone()]);
    let mut losses = Vec::new();
    project(&ctx, &mut ir, &poses, &protected, &mut losses).unwrap();
    assert_eq!(
        ir.model.occurrences[0].transform,
        Some(Transform::identity())
    );
    assert_eq!(
        ir.model.occurrences[1].transform,
        Some(Transform::identity())
    );
    assert!((ir.model.occurrences[2].transform.unwrap().rows()[0][3] - 10.0).abs() < 1e-9);
    assert!(losses
        .iter()
        .any(|loss| loss.code == F3dLossCode::OperationPoseDisagrees.kind()));
}

/// A version-4 table with an empty path, the path-ordinal marker `marker`
/// with `values`, a cross-segment reference, the entry cursor `cursor`, and
/// one entry for each X translation.
fn history_frame(marker: u8, values: &[u32], cursor: u32, translations: &[f64]) -> Vec<u8> {
    let mut body = 3_u32.to_le_bytes().to_vec();
    body.extend(b"318");
    body.extend(20_u64.to_le_bytes());
    body.extend(0_u32.to_le_bytes());
    body.extend([0; 6]);
    body.extend(0_u32.to_le_bytes());
    body.extend(0_u32.to_le_bytes());
    body.push(marker);
    body.extend(u32::try_from(values.len()).unwrap().to_le_bytes());
    for value in values {
        body.extend(value.to_le_bytes());
    }
    body.push(1);
    body.extend(8_u64.to_le_bytes());
    body.extend([0, 1]);
    body.extend(1_u32.to_le_bytes());
    body.extend(local_reference(3));
    body.extend(cursor.to_le_bytes());
    body.extend(u32::try_from(translations.len()).unwrap().to_le_bytes());
    for (index, translation) in translations.iter().enumerate() {
        body.extend([1, 0]);
        body.extend(local_reference(30 + u64::try_from(index).unwrap()));
        body.push(0);
        let mut matrix = IDENTITY_ROWS;
        matrix[0][3] = *translation;
        for value in matrix.into_iter().flatten() {
            body.extend(value.to_le_bytes());
        }
    }
    body
}

/// The entry at the cursor gives the pose of the saved timeline position. The
/// entries of rolled-back items follow it.
#[test]
fn a_table_gives_the_pose_of_the_entry_at_its_cursor() {
    let world = |x: f64| {
        let mut world = IDENTITY_ROWS;
        world[0][3] = x;
        world
    };
    // One entry is a flag pair, a reference of eleven bytes, the identity flag
    // and a matrix.
    let entry_length = 2 + 11 + 1 + 128;
    let entries = 3;
    let last = entry_frame(1, &[10], 3, [1, 0], world(4.0));
    let run_at = last.len() - entries * entry_length;
    let with_cursor = |cursor: u32| {
        let mut body = last.clone();
        body[run_at - 8..run_at - 4].copy_from_slice(&cursor.to_le_bytes());
        for (at, x) in [(0, 1.0_f64), (1, 2.0)] {
            let translation_at = run_at + at * entry_length + 14 + 24;
            body[translation_at..translation_at + 8].copy_from_slice(&x.to_le_bytes());
        }
        body
    };
    for (cursor, x) in [(0, 1.0), (1, 2.0), (2, 4.0)] {
        assert_eq!(parse(&with_cursor(cursor)).unwrap().matrix, world(x));
    }
    assert!(parse(&with_cursor(3)).is_none());
    // No operation is applied, so no entry gives a pose.
    assert!(parse(&with_cursor(u32::MAX)).is_none());
}

#[test]
fn a_pose_history_keeps_every_entry_and_the_cursor() {
    let body = history_frame(3, &[1], 1, &[0.0, 1.0, 2.0]);
    let history = parse_history(&body, 4).expect("pose history");
    assert!(history.path_record_indices.is_empty());
    assert_eq!(history.cursor, Some(1));
    let entries = history
        .entries
        .iter()
        .map(|entry| (entry.operation_record_index, entry.matrix[0][3]))
        .collect::<Vec<_>>();
    assert_eq!(entries, [(30, 0.0), (31, 1.0), (32, 2.0)]);
    for end in 0..body.len() {
        assert!(
            parse_history(&body[..end], 4).is_none(),
            "truncated at {end}"
        );
    }
    // An empty path names no occurrence record, so it states no current pose.
    assert!(parse(&history_frame(3, &[1], 0, &[1.0])).is_none());
    // The cursor is none, or an entry of the run.
    let open = history_frame(3, &[1], u32::MAX, &[1.0]);
    assert_eq!(parse_history(&open, 4).unwrap().cursor, None);
    assert!(parse_history(&history_frame(3, &[1], 1, &[1.0]), 4).is_none());
    // Value counts and markers of an empty path.
    assert!(parse_history(&history_frame(3, &[6, 15], 0, &[1.0]), 4).is_some());
    let empty = parse_history(&history_frame(2, &[], u32::MAX, &[]), 4).unwrap();
    assert!(empty.entries.is_empty());
    assert!(parse_history(&history_frame(2, &[1], 0, &[1.0]), 4).is_none());
    assert!(parse_history(&history_frame(4, &[1], 0, &[1.0]), 4).is_none());
    // The path-ordinal field is a version-4 member.
    assert!(parse_history(&body, 3).is_none());
}

#[test]
fn only_the_empty_form_of_a_table_with_field_byte_3_is_read_without_a_charge() {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let read = |body: &[u8]| {
        let mut table = OperationTables::default();
        register(&ctx, &mut table, "Design/BulkStream.dat", body, Some(4)).unwrap();
        assert!(table.poses.is_empty());
        table.native.count()
    };
    let empty = history_frame(3, &[], u32::MAX, &[]);
    assert_eq!(read(&empty), 0);
    let reference = cross_segment_reference();
    let field_at = 15 + 4 + 6 + 4 + 4;
    let mut local = empty.clone();
    local.drain(field_at + 5..field_at + 5 + reference.len());
    assert_eq!(read(&local), 0);

    let with_path = |ordinals: &[u8]| {
        let mut body = empty.clone();
        body[field_at - 4..field_at].copy_from_slice(&1_u32.to_le_bytes());
        body.splice(
            field_at..field_at + 5,
            [local_reference(10).as_slice(), ordinals].concat(),
        );
        body
    };
    for (name, body) in [
        ("a value", history_frame(3, &[1], u32::MAX, &[])),
        ("an entry", history_frame(3, &[], 0, &[1.0])),
        ("a value and an entry", history_frame(3, &[1], 0, &[1.0])),
        ("a cursor", history_frame(3, &[], 0, &[])),
        ("a path", with_path(&[3, 0, 0, 0, 0])),
        (
            "a path and a value",
            with_path(&[3, 1, 0, 0, 0, 1, 0, 0, 0]),
        ),
    ] {
        assert_eq!(read(&body), 1, "{name}");
    }
}

#[test]
fn a_table_that_names_an_occurrence_without_an_entry_counts_as_unread() {
    let mut path = history_frame(2, &[], u32::MAX, &[]);
    let path_at = 15 + 4 + 6 + 4;
    path.splice(
        path_at..path_at + 9,
        [
            1_u32.to_le_bytes().as_slice(),
            local_reference(10).as_slice(),
            &[2, 1, 0, 0, 0, 6, 0, 0, 0],
        ]
        .concat(),
    );
    for (name, body, histories, unread) in [
        ("no occurrence", history_frame(3, &[], u32::MAX, &[]), 0, 0),
        ("a number", history_frame(3, &[6], u32::MAX, &[]), 0, 1),
        ("a reference", path, 0, 1),
        ("an entry", history_frame(3, &[6], 0, &[1.0]), 1, 0),
    ] {
        let history = parse_history(&body, 4);
        assert!(history.is_some(), "{name}");
        let mut found = StreamPoseHistories::default();
        found.add(history).expect("record pose history");
        assert_eq!(
            (found.histories.len(), found.unread),
            (histories, unread),
            "{name}"
        );
    }
    let mut found = StreamPoseHistories::default();
    found.add(None).expect("record unread pose history");
    assert_eq!(found.unread, 1);
}

#[test]
fn a_pose_history_reads_the_path_forms_of_every_version() {
    let long = frame(6, true);
    for version in 1..=4 {
        let history = parse_history(&long, version).expect("pose history");
        assert_eq!(history.path_record_indices, [10], "version {version}");
        assert_eq!(history.cursor, Some(0));
    }
    assert!(parse_history(&long, 0).is_none());
    assert!(parse_history(&frame(2, true), 0).is_some());
    assert!(parse_history(&long, 5).is_none());
}

fn project_chain(
    chain: &[(u64, [[f64; 4]; 3])],
    version: u32,
    world: [[f64; 4]; 4],
) -> (Vec<Transform>, Vec<cadmpeg_ir::report::loss::LossNote>) {
    project_table(chain, version, 2, [1, 0], world)
}

fn entry_frame(
    version: u32,
    path: &[u64],
    entries: u32,
    final_flags: [u8; 2],
    world: [[f64; 4]; 4],
) -> Vec<u8> {
    let mut body = table_head(if version == 0 { 2 } else { 6 }, path);
    let count = u32::try_from(path.len()).unwrap();
    if version == 4 {
        body.push(2);
        body.extend(count.to_le_bytes());
        for ordinal in 1..=count {
            body.extend(ordinal.to_le_bytes());
        }
        body.extend(cross_segment_reference());
    }
    body.extend(local_reference(3));
    body.extend((entries - 1).to_le_bytes());
    body.extend(entries.to_le_bytes());
    for entry in 1..=entries {
        body.extend(if entry == entries {
            final_flags
        } else {
            [1, 0]
        });
        body.extend(local_reference(30));
        body.push(0);
        for value in world.iter().flatten() {
            body.extend(value.to_le_bytes());
        }
    }
    body
}

fn project_table(
    chain: &[(u64, [[f64; 4]; 3])],
    version: u32,
    entries: u32,
    final_flags: [u8; 2],
    world: [[f64; 4]; 4],
) -> (Vec<Transform>, Vec<cadmpeg_ir::report::loss::LossNote>) {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let (mut ir, poses) = model();
    let template = ir.model.occurrences[0].clone();
    let mut references = Vec::new();
    ir.model.occurrences.clear();
    for (at, (record, placement)) in chain.iter().enumerate() {
        let mut reference = reference();
        reference.id = format!("f3d:xref:reference#{at}-occurrence-0");
        reference
            .placement_source
            .as_mut()
            .unwrap()
            .carrier_record_index = *record;
        let mut centimetres = IDENTITY_ROWS;
        for (row, stored) in centimetres.iter_mut().zip(placement) {
            *row = *stored;
            row[3] /= 10.0;
        }
        reference.transform = centimetres.try_into().ok();
        let mut occurrence = template.clone();
        occurrence.id = format!("f3d:model:occurrence#{at}").try_into().unwrap();
        occurrence.transform = Transform::affine(*placement);
        occurrence.native_ref = cadmpeg_ir::native::native_record_id(&reference.id);
        ir.model.occurrences.push(occurrence);
        references.push(reference);
    }
    ir.native
        .namespace_any_mut(cadmpeg_ir::codec_id!("f3d"))
        .set_arena(&ctx, "xref_references", &references)
        .unwrap();
    let parents = (0..chain.len())
        .map(|at| at.checked_sub(1))
        .collect::<Vec<_>>();
    ir.model.product_definitions = crate::tree::owned_by(&mut ir.model.occurrences, &parents);
    let mut pose = poses.into_values().next().unwrap();
    pose.matrix = world;
    pose.path_record_indices = chain.iter().map(|(record, _)| *record).collect();
    pose.outer_record_index = (chain.len() > 1).then(|| chain[0].0);
    pose.table_version = Some(version);
    pose.path_ordinal = (version == 4).then_some(1);
    pose.frame = entry_frame(
        version,
        &pose.path_record_indices,
        entries,
        final_flags,
        world,
    );
    assert_eq!(parse(&pose.frame).unwrap().matrix, world);
    let poses = BTreeMap::from([(references.last().unwrap().id.clone(), pose)]);
    let mut losses = Vec::new();
    project(&ctx, &mut ir, &poses, &BTreeSet::new(), &mut losses).unwrap();
    let transforms = ir
        .model
        .occurrences
        .iter()
        .map(|occurrence| occurrence.transform.unwrap())
        .collect();
    (transforms, losses)
}

fn assert_rows(actual: Transform, expected: [[f64; 4]; 3]) {
    for (actual, expected) in actual
        .rows()
        .iter()
        .flatten()
        .zip(expected.iter().flatten())
    {
        assert!((actual - expected).abs() < 1e-9, "{actual} {expected}");
    }
}

fn frame_assumed(losses: &[cadmpeg_ir::report::loss::LossNote]) -> usize {
    losses
        .iter()
        .filter(|loss| loss.code == F3dLossCode::OperationPoseFrameAssumed.kind())
        .count()
}

const TURNED: [[f64; 4]; 3] = [
    [0.0, -1.0, 0.0, 100.0],
    [1.0, 0.0, 0.0, 0.0],
    [0.0, 0.0, 1.0, 0.0],
];

const fn shifted(x: f64, y: f64, z: f64) -> [[f64; 4]; 3] {
    [[1.0, 0.0, 0.0, x], [0.0, 1.0, 0.0, y], [0.0, 0.0, 1.0, z]]
}

const TURNED_30: [[f64; 4]; 4] = [
    [0.0, -1.0, 0.0, 7.0],
    [1.0, 0.0, 0.0, 0.0],
    [0.0, 0.0, 1.0, 0.0],
    [0.0, 0.0, 0.0, 1.0],
];

#[test]
fn an_unsettled_table_form_keeps_its_losses() {
    let charged = |losses: &[cadmpeg_ir::report::loss::LossNote], code: F3dLossCode| {
        losses.iter().any(|loss| loss.code == code.kind())
    };
    for (version, references, entries, flags, version_assumed, frame_assumed) in [
        (0, 2, 2, [1, 0], false, true),
        (1, 2, 2, [1, 0], false, false),
        (1, 3, 2, [1, 0], false, true),
        (1, 2, 1, [1, 0], false, true),
        (1, 2, 2, [0, 0], false, true),
        (2, 1, 2, [1, 0], false, false),
        (2, 1, 1, [1, 0], true, false),
        (2, 2, 2, [1, 0], false, false),
        (2, 3, 2, [1, 0], false, false),
        (2, 4, 2, [1, 0], true, true),
        (2, 2, 1, [1, 0], true, true),
        (2, 2, 2, [0, 0], true, true),
        (3, 2, 2, [1, 0], true, true),
        (4, 2, 2, [1, 0], false, false),
        (4, 2, 1, [1, 0], false, false),
        (4, 3, 1, [1, 0], false, false),
        (4, 3, 2, [1, 0], false, true),
        (4, 4, 1, [1, 0], false, true),
        (4, 2, 2, [0, 0], false, true),
    ] {
        let mut chain = vec![(12, TURNED)];
        chain.extend(
            (13..)
                .take(references)
                .map(|record| (record, shifted(0.0, 0.0, 0.0))),
        );
        chain.truncate(references);
        let last = chain.last_mut().unwrap();
        *last = (10, shifted(0.0, 5.0, 0.0));
        let (_, losses) = project_table(&chain, version, entries, flags, TURNED_30);
        let form = (version, references, entries, flags);
        assert_eq!(
            charged(&losses, F3dLossCode::OperationPoseVersionAssumed),
            version_assumed,
            "{form:?}"
        );
        assert_eq!(
            charged(&losses, F3dLossCode::OperationPoseFrameAssumed),
            frame_assumed,
            "{form:?}"
        );
    }
}

/// The entries of rolled-back items do not settle the form of a table.
#[test]
fn only_the_entries_up_to_the_cursor_settle_a_form() {
    for version in [1, 2] {
        let mut pose = model().1.into_values().next().unwrap();
        pose.table_version = Some(version);
        pose.path_ordinal = None;
        pose.frame = entry_frame(version, &[10], 2, [1, 0], TURNED_30);
        assert!(pose.has_settled_form(), "{version}");
        let cursor_at = pose.frame.len() - 2 * (2 + 11 + 1 + 128) - 8;
        assert_eq!(pose.frame[cursor_at..cursor_at + 4], 1_u32.to_le_bytes());
        pose.frame[cursor_at..cursor_at + 4].copy_from_slice(&0_u32.to_le_bytes());
        assert!(parse(&pose.frame).is_some(), "{version}");
        assert!(!pose.has_settled_form(), "{version}");
    }
}

#[test]
fn a_mirrored_outer_occurrence_gives_its_mirrored_inner_placement() {
    let mirror = |x: f64, y: f64| {
        [
            [-1.0, 0.0, 0.0, x],
            [0.0, 1.0, 0.0, y],
            [0.0, 0.0, 1.0, 0.0],
        ]
    };
    let mut world = IDENTITY_ROWS;
    world[0][3] = 10.0;
    world[1][3] = 3.0;
    let (placed, _) = project_chain(
        &[(12, mirror(100.0, 0.0)), (10, mirror(0.0, 30.0))],
        1,
        world,
    );
    assert_rows(placed[0], mirror(100.0, 0.0));
    assert_rows(placed[1], mirror(0.0, 30.0));
}

#[test]
fn native_operation_tables_name_every_duplicate_and_unread_frame() {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let stream = "Design/BulkStream.dat";
    let scope = cadmpeg_f3d_native::ids::native_scope(stream);
    let mut table = OperationTables::default();
    assert!(table.poses.is_empty());
    assert_eq!(table.native, NamedRecords::default());
    register(&ctx, &mut table, stream, &[], Some(1)).unwrap();
    assert!(table.poses.is_empty());
    assert_eq!(table.native, NamedRecords::from_iter([scope.as_str()]));

    let mut table = OperationTables::default();
    for carrier in [20_u64, 21, 22] {
        let mut body = frame(6, true);
        let start = header::RECORD_INDEX;
        body.get_mut(start..start + 8)
            .unwrap()
            .copy_from_slice(&carrier.to_le_bytes());
        register(&ctx, &mut table, stream, &body, Some(1)).unwrap();
        assert_eq!(table.poses.len(), 1);
        if carrier == 20 {
            assert!(table.poses.values().all(Option::is_some));
            assert!(table.native.is_empty());
        } else {
            assert!(table.poses.values().all(Option::is_none));
            let names = (20..=carrier)
                .map(|record| format!("{scope} record {record}"))
                .collect::<Vec<_>>();
            assert_eq!(table.native, names.iter().map(String::as_str).collect());
        }
    }
}

#[test]
fn a_definition_whose_owners_hold_each_other_binds_no_table() {
    use cadmpeg_ir::products::{ProductDefinition, Storage};

    let (mut ir, _) = model();
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let names = ["a", "b"].map(|name| {
        cadmpeg_ir::ids::ProductDefinitionId::mint(format!("f3d:model:definition#{name}")).unwrap()
    });
    for (position, name) in names.iter().enumerate() {
        ir.model.occurrences[position].prototype = name.clone();
        let mut definition = ProductDefinition::new(name.clone(), Storage::Embedded);
        definition.occurrences = vec![ir.model.occurrences[1 - position].id.clone()];
        ir.model.product_definitions.push(definition);
    }
    let stream = "Design/BulkStream.dat";
    let mut table = OperationTables::default();
    register(&ctx, &mut table, stream, &frame(6, true), Some(1)).unwrap();
    let roots = BTreeMap::from([(
        cadmpeg_f3d_native::ids::native_scope(stream),
        RootComponent {
            record: 3,
            entity: 50,
        },
    )]);
    let namespace = ir
        .native
        .own(cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec));
    let bound = bind(
        &ctx,
        namespace.unwrap(),
        &ir.model,
        table,
        &roots,
        (&[], &BTreeMap::new()),
        &mut Vec::new(),
    );
    assert!(matches!(bound, Err(CodecError::Malformed(_))), "{bound:?}");
}

/// Each table has the final entry of operation 31.
#[test]
fn the_last_operation_is_that_of_the_table_of_the_placement_alone() {
    let stream = cadmpeg_f3d_native::ids::native_scope("Design/BulkStream.dat");
    for (paths, expected) in [
        (&[&[10_u64][..]][..], Some(31)),
        (&[&[12, 10]], Some(31)),
        (&[&[12, 10], &[13, 10]], None),
        (&[&[10], &[12, 10]], Some(31)),
        (&[&[10], &[10]], None),
        (&[&[12]], None),
    ] {
        let mut last = LastOperations::default();
        for path in paths {
            let ordinals = (1..).take(path.len()).collect::<Vec<u32>>();
            let count = u32::try_from(path.len()).unwrap();
            let body = path_ordinal_frame(path, count, &ordinals);
            let history = parse_history(&body, 4).unwrap();
            last.add(stream.clone(), &history, &BTreeMap::new());
        }
        assert_eq!(last.of(&stream, 10), expected, "{paths:?}");
        assert_eq!(last.of("f3d:other", 10), None);
    }
}

#[test]
fn a_table_that_stores_occurrence_numbers_names_its_occurrence_by_number() {
    let history = |removed: bool| PoseHistory {
        path_record_indices: Vec::new(),
        path_numbers: vec![4],
        cursor: Some(0),
        entries: vec![PoseEntry {
            operation_record_index: 30,
            flags: if removed { [1, 1] } else { [1, 0] },
            matrix: IDENTITY_ROWS,
        }],
    };
    for (removed, number, expected) in [(false, 4, Some(30)), (false, 5, None), (true, 4, None)] {
        let mut last = LastOperations::default();
        last.add(
            "f3d:design".to_owned(),
            &history(removed),
            &BTreeMap::from([(number, 10)]),
        );
        assert_eq!(last.of("f3d:design", 10), expected, "{removed}, {number}");
    }
}
