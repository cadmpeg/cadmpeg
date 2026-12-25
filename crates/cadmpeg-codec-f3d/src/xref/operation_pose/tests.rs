// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::indexing_slicing)]

mod recorded_container;

use std::collections::BTreeSet;

use super::*;
use crate::loss::F3dLossCode;
use crate::records::xref::XrefOperationPose;
use crate::test_support::local_reference;
use crate::xref_compose::operation_pose::{bind, bind_source_roots, project, RootComponent};
use cadmpeg_ir::products::Occurrence;

/// An operation table through its placement path, with `prefix` zero bytes
/// before the path count.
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

/// A version 4 table: a path of placement references, the path-ordinal field
/// with `ordinals` values after its count, and two entries, the last with an
/// explicit matrix.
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

#[test]
fn version_4_table_poses_the_occurrence_of_its_one_reference_path() {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let stream = "Design/BulkStream.dat";
    let body = path_ordinal_frame(&[10], 1, &[1]);
    let pose = parse(&body).expect("version 4 table");
    assert_eq!(pose.target_record_index, 10);
    assert_eq!(pose.matrix[1][3], 2.5);
    assert_eq!(pose.source_root_record_index, 3);
    let mut table = OperationTables::default();
    register(&ctx, &mut table, stream, &body, Some(4)).unwrap();
    assert_eq!(table.native, 0);
    assert_eq!(
        table
            .poses
            .get(&(crate::ids::native_scope(stream), vec![10]))
            .and_then(Option::as_ref)
            .map(|pose| pose.path_ordinal),
        Some(Some(1))
    );
    let mut reference = reference();
    reference.operation_pose = Some(XrefOperationPose {
        carrier_record_index: 20,
        frame_bytes: body.clone().into(),
        transform: Some(pose.matrix.try_into().unwrap()),
    });
    assert!(reference_matches(&reference));
    // The other versions read another grammar.
    for version in [0, 1, 2, 3, 5] {
        let mut table = OperationTables::default();
        register(&ctx, &mut table, stream, &body, Some(version)).unwrap();
        assert!(table.poses.is_empty(), "version {version}");
        assert_eq!(table.native, 1);
    }
    for end in 0..body.len() {
        assert!(parse(&body[..end]).is_none(), "truncated at {end}");
    }
    // The field marker is 2 and its count is 1.
    assert!(parse(&path_ordinal_frame(&[10], 2, &[1, 2])).is_none());
    assert!(parse(&path_ordinal_frame(&[10], 0, &[])).is_none());
    let mut marker = body.clone();
    let marker_at = 15 + 4 + 6 + 4 + 4 + local_reference(10).len();
    assert_eq!(marker[marker_at], 2);
    marker[marker_at] = 3;
    assert!(parse(&marker).is_none());
    // The ordinal value does not select the grammar.
    assert_eq!(
        parse(&path_ordinal_frame(&[10], 1, &[7])).map(|pose| pose.path_ordinal),
        Some(Some(7))
    );
    assert_eq!(parse(&frame(6, true)).unwrap().path_ordinal, None);
    assert_eq!(
        parse(&path_ordinal_frame(&[10], 1, &[7])).map(|pose| pose.target_record_index),
        Some(10)
    );
    // Three-reference version 4 paths parse cleanly.
    let three = path_ordinal_frame(&[12, 10, 11], 3, &[1, 2, 3]);
    let parsed_three = parse(&three).expect("three-ref path ordinal table");
    assert_eq!(parsed_three.target_record_index, 11);
    assert_eq!(parsed_three.path_record_indices, vec![12, 10, 11]);
    assert_eq!(parsed_three.path_ordinal, Some(1));
    // Empty paths and null placements stay native.
    for refused in [
        path_ordinal_frame(&[], 0, &[]),
        path_ordinal_frame(&[0], 1, &[1]),
    ] {
        assert!(parse(&refused).is_none());
        let mut table = OperationTables::default();
        register(&ctx, &mut table, stream, &refused, Some(4)).unwrap();
        assert!(table.poses.is_empty());
        assert_eq!(table.native, 1);
    }
}

fn cross_segment_reference() -> Vec<u8> {
    let mut reference = vec![1];
    reference.extend(8_u64.to_le_bytes());
    reference.extend([0, 1]);
    reference.extend(1_u32.to_le_bytes());
    reference
}

#[test]
fn version_4_table_can_store_a_cross_segment_reference_after_its_ordinals() {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let plain = path_ordinal_frame(&[12, 10], 2, &[1, 2]);
    let component_at = 15 + 4 + 6 + 4 + 4 + 2 * local_reference(10).len() + 5 + 8;
    let component = local_reference(3);
    assert_eq!(
        plain[component_at..component_at + component.len()],
        component
    );
    let crossing = cross_segment_reference();
    let mut body = plain.clone();
    body.splice(component_at..component_at, crossing.iter().copied());
    let mut read = parse(&body).unwrap();
    assert!(read.crosses_segment);
    read.crosses_segment = false;
    assert_eq!(Some(read), parse(&plain));
    let mut table = OperationTables::default();
    register(&ctx, &mut table, "Design/BulkStream.dat", &body, Some(4)).unwrap();
    assert_eq!((table.native, table.poses.len()), (0, 1));
    for end in 0..body.len() {
        assert!(parse(&body[..end]).is_none(), "truncated at {end}");
    }
    // The component reference stays local, and one such reference is read.
    let mut without = body.clone();
    without.drain(component_at + crossing.len()..component_at + crossing.len() + component.len());
    assert!(parse(&without).is_none());
    let mut twice = body;
    twice.splice(component_at..component_at, crossing.iter().copied());
    assert!(parse(&twice).is_none());
    // A table without the path-ordinal field stores no such reference.
    let mut unmarked = frame(6, true);
    let component_at = 15 + 4 + 6 + 4 + 4 + local_reference(10).len();
    unmarked.splice(component_at..component_at, crossing);
    assert!(parse(&unmarked).is_none());
}

/// The table of the root instance: an empty path and no entries, with the
/// path-ordinal field and a cross-segment reference in version 4.
fn empty_frame(version: u32) -> Vec<u8> {
    let mut body = 3_u32.to_le_bytes().to_vec();
    body.extend(b"318");
    body.extend(20_u64.to_le_bytes());
    body.extend(0_u32.to_le_bytes());
    body.extend(std::iter::repeat_n(0, if version == 0 { 2 } else { 6 }));
    body.extend(0_u32.to_le_bytes());
    body.extend(0_u32.to_le_bytes());
    if version == 4 {
        body.push(2);
        body.extend(0_u32.to_le_bytes());
        body.push(1);
        body.extend(8_u64.to_le_bytes());
        body.extend([0, 1]);
        body.extend(1_u32.to_le_bytes());
    }
    body.extend(local_reference(3));
    body.extend(u32::MAX.to_le_bytes());
    body.extend(0_u32.to_le_bytes());
    body
}

#[test]
fn a_table_without_entries_states_no_pose_and_no_loss() {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    for version in 0..=4 {
        let body = empty_frame(version);
        let mut table = OperationTables::default();
        register(
            &ctx,
            &mut table,
            "Design/BulkStream.dat",
            &body,
            Some(version),
        )
        .unwrap();
        assert!(table.poses.is_empty());
        assert_eq!(table.native, 0, "version {version}");
        assert!(parse(&body).is_none());
        // A cursor that names an entry of an empty run stays native.
        let mut named = body.clone();
        let cursor_at = named.len() - 8;
        named[cursor_at..cursor_at + 4].copy_from_slice(&0_u32.to_le_bytes());
        register(
            &ctx,
            &mut table,
            "Design/BulkStream.dat",
            &named,
            Some(version),
        )
        .unwrap();
        assert_eq!(table.native, 1, "version {version}");
    }
}

#[test]
fn a_table_that_names_an_occurrence_and_has_no_entries_stays_native() {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let entryless = |body: Vec<u8>, component_at: usize| {
        let mut body = body;
        body.truncate(component_at + local_reference(3).len());
        body.extend(u32::MAX.to_le_bytes());
        body.extend(0_u32.to_le_bytes());
        body
    };
    let one = local_reference(10).len();
    for (version, body, component_at) in [
        (0, frame(2, true), 15 + 4 + 2 + 4 + 4 + one),
        (1, frame(6, true), 15 + 4 + 6 + 4 + 4 + one),
        (4, frame(6, true), 15 + 4 + 6 + 4 + 4 + one),
        (
            4,
            path_ordinal_frame(&[12, 10], 2, &[1, 2]),
            15 + 4 + 6 + 4 + 4 + 2 * one + 5 + 8,
        ),
    ] {
        let read = |body: &[u8]| {
            let mut table = OperationTables::default();
            register(
                &ctx,
                &mut table,
                "Design/BulkStream.dat",
                body,
                Some(version),
            )
            .unwrap();
            (table.poses.len(), table.native)
        };
        assert_eq!(read(&body), (1, 0), "version {version}");
        assert_eq!(
            read(&entryless(body, component_at)),
            (0, 1),
            "version {version}"
        );
    }
}

#[test]
fn a_version_4_table_that_fits_neither_layout_stays_native() {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let native = |body: &[u8]| {
        let mut table = OperationTables::default();
        register(&ctx, &mut table, "Design/BulkStream.dat", body, Some(4)).unwrap();
        let untargeted = direct_table_targets([(4, body)]).is_empty();
        (table.poses.len(), table.native, untargeted) == (0, 1, true)
    };
    for body in [
        frame(6, true),
        path_ordinal_frame(&[10], 1, &[1]),
        path_ordinal_frame(&[12, 10], 2, &[1, 2]),
    ] {
        assert!(!native(&body));
        for length in 15..body.len() {
            assert!(native(&body[..length]), "cut at {length}");
        }
        for extra in 1..=16 {
            let mut longer = body.clone();
            longer.resize(body.len() + extra, 0);
            assert!(native(&longer), "{extra} bytes too long");
        }
    }
    // Bytes between the path and the component reference that are not the
    // path-ordinal field.
    let component_at = 15 + 4 + 6 + 4 + 4 + local_reference(10).len();
    for inserted in [
        &[0][..],
        &[2],
        &[2, 1, 0, 0, 0],
        &[3, 1, 0, 0, 0, 1, 0, 0, 0],
    ] {
        let mut body = frame(6, true);
        body.splice(component_at..component_at, inserted.iter().copied());
        assert!(native(&body), "{inserted:?}");
    }
}

#[test]
fn version_4_table_can_omit_the_path_ordinal_field() {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let body = frame(6, true);
    let mut table = OperationTables::default();
    register(&ctx, &mut table, "Design/BulkStream.dat", &body, Some(4)).unwrap();
    assert_eq!(table.native, 0);
    let pose = table.poses.into_values().next().unwrap().unwrap();
    assert_eq!(pose.path_ordinal, None);
    assert_eq!(pose.matrix[0][3], 1.0);
    assert_eq!(direct_table_targets([(4, body.as_slice())]), [10].into());
}

#[test]
fn version_4_paths_project_the_final_matrix_in_the_root_component_frame() {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    for path in [vec![10], vec![12, 10]] {
        let (mut ir, _) = model();
        ir.model.occurrences.truncate(1);
        let mut outer = ir.model.occurrences[0].clone();
        outer.id = "f3d:model:occurrence#outer".try_into().unwrap();
        outer.transform = Transform::affine([
            [1.0, 0.0, 0.0, 40.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ]);
        let mut outer_reference = reference();
        outer_reference.id = "f3d:xref:reference#1-occurrence-1".into();
        outer_reference.ordinal = 1;
        outer_reference.occurrence_ordinal = 1;
        outer.native_ref = cadmpeg_ir::native::native_record_id(&outer_reference.id);
        ir.model.occurrences.push(outer);
        outer_reference
            .placement_source
            .as_mut()
            .unwrap()
            .carrier_record_index = 12;
        let inner_reference = reference();
        ir.native
            .namespace_any_mut(cadmpeg_ir::codec_id!("f3d"))
            .set_arena(
                &ctx,
                "xref_references",
                &[inner_reference.clone(), outer_reference],
            )
            .unwrap();
        let mut occurrences = ir.model.occurrences.clone();
        ir.model.product_definitions = crate::tree::owned_by(&mut occurrences, &[Some(1), None]);
        ir.model.occurrences = occurrences;
        let ordinals = if path.len() == 1 { vec![7] } else { vec![7, 8] };
        let body = path_ordinal_frame(&path, u32::try_from(path.len()).unwrap(), &ordinals);
        let parsed = parse(&body).unwrap();
        assert_eq!(parsed.target_record_index, 10);
        let mut table = OperationTables::default();
        register(&ctx, &mut table, "Design/BulkStream.dat", &body, Some(4)).unwrap();
        assert_eq!(table.native, 0);
        let pose = table.poses.into_values().next().unwrap().unwrap();
        let poses = BTreeMap::from([(inner_reference.id, pose)]);
        project(&ctx, &mut ir, &poses, &BTreeSet::new(), &mut Vec::new()).unwrap();
        let mut expected = crate::design::components::neutral_transform(parsed.matrix)
            .unwrap()
            .rows();
        expected[0][3] -= 40.0;
        assert_eq!(ir.model.occurrences[0].transform.unwrap().rows(), expected);
        assert_eq!(
            ir.model.occurrences[1].transform.unwrap().rows()[0][3],
            40.0
        );
    }
}

#[test]
fn version_4_partial_outer_binding_keeps_every_instance_on_its_stored_pose() {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    for bound_first in [false, true] {
        let (mut ir, _) = model();
        let inner_reference = reference();
        let mut outer_reference = reference();
        outer_reference.id = "f3d:xref:reference#outer".into();
        outer_reference
            .placement_source
            .as_mut()
            .unwrap()
            .carrier_record_index = 12;
        let mut member_reference = reference();
        member_reference.id = "f3d:xref:reference#member".into();
        member_reference.placement_source.as_mut().unwrap().stream =
            "f3d:Member/BulkStream.dat".into();
        for reference in [&outer_reference, &member_reference] {
            let mut parent = ir.model.occurrences[0].clone();
            parent.id = format!("{}:parent", reference.id).try_into().unwrap();
            parent.native_ref = cadmpeg_ir::native::native_record_id(&reference.id);
            ir.model.occurrences.push(parent);
        }
        ir.native
            .namespace_any_mut(cadmpeg_ir::codec_id!("f3d"))
            .set_arena(
                &ctx,
                "xref_references",
                &[inner_reference.clone(), outer_reference, member_reference],
            )
            .unwrap();
        let parents = if bound_first {
            [Some(2), Some(3), None, None]
        } else {
            [Some(3), Some(2), None, None]
        };
        ir.model.product_definitions = crate::tree::owned_by(&mut ir.model.occurrences, &parents);
        ir.model.occurrences[1].prototype = ir.model.occurrences[0].prototype.clone();
        let before = ir.model.occurrences.clone();
        let body = path_ordinal_frame(&[12, 10], 2, &[7, 8]);
        let mut tables = OperationTables::default();
        register(&ctx, &mut tables, "Design/BulkStream.dat", &body, Some(4)).unwrap();
        let pose = tables.poses.into_values().next().unwrap().unwrap();
        let poses = BTreeMap::from([(inner_reference.id, pose)]);
        let mut losses = Vec::new();
        assert_eq!(
            project(&ctx, &mut ir, &poses, &BTreeSet::new(), &mut losses).unwrap(),
            0
        );
        assert_eq!(ir.model.occurrences, before);
        assert_eq!(
            losses
                .iter()
                .filter(|loss| loss.code == F3dLossCode::OperationPoseNative.kind())
                .count(),
            1
        );
        assert!(!losses
            .iter()
            .any(|loss| loss.code == F3dLossCode::OperationPoseApplied.kind()));
        let references = ir
            .native
            .namespace_any("f3d")
            .unwrap()
            .arena_as::<XrefReference>("xref_references")
            .unwrap();
        assert!(references
            .iter()
            .all(|reference| reference.operation_pose.is_none()));
    }
}

fn reference() -> XrefReference {
    crate::test_support::placed_xref_reference(0, "f3d:Design/BulkStream.dat", 10)
}

#[test]
fn operation_pose_gate_and_validators_accept_both_prologues_and_matrix_forms() {
    for prefix in [2, 6] {
        for explicit in [false, true] {
            let body = frame(prefix, explicit);
            let pose = parse(&body).unwrap();
            let matrix = pose.matrix;
            assert_eq!(pose.target_record_index, 10);
            assert_eq!(matrix[0][3], if explicit { 1.0 } else { 0.0 });
            let mut reference = reference();
            reference.operation_pose = Some(XrefOperationPose {
                carrier_record_index: 20,
                frame_bytes: body.clone().into(),
                transform: Some(matrix.try_into().unwrap()),
            });
            assert!(reference_matches(&reference));
            let mut local = DesignComponentOccurrence::try_new(crate::records::feature::assembly_features::DesignComponentOccurrenceDraft {
                id: "local".into(), class_tag: "318".to_owned().try_into().unwrap(), record_index: 10, byte_offset: 0,
                component_record_index: 3, component_guid: "00000000-0000-0000-0000-000000000003".to_owned().try_into().unwrap(),
                occurrence_guid: "00000000-0000-0000-0000-000000000010".to_owned().try_into().unwrap(),
                placement: crate::records::feature::assembly_features::DesignComponentOccurrencePlacement::Base, owner_entity: 4,
            }).unwrap();
            local.operation_pose = reference.operation_pose.clone();
            assert!(local_matches(&local));
            for end in 0..body.len() {
                let truncated = &body[..end];
                assert!(parse(truncated).is_none());
                reference.operation_pose.as_mut().unwrap().frame_bytes = truncated.to_vec().into();
                local.operation_pose = reference.operation_pose.clone();
                assert!(!reference_matches(&reference));
                assert!(!local_matches(&local));
            }
            reference.operation_pose.as_mut().unwrap().frame_bytes = body.into();
            reference
                .placement_source
                .as_mut()
                .unwrap()
                .carrier_record_index = 11;
            assert!(!reference_matches(&reference));
        }
    }
}

#[test]
fn operation_pose_refuses_cursor_flags_nonrigid_and_tail() {
    let body = frame(6, true);
    let mut bad_tag = body.clone();
    bad_tag[4..7].copy_from_slice(b"abc");
    assert!(parse(&bad_tag).is_none());
    let matrix_at = body.len() - 128;
    let cursor_at = matrix_at - 22;
    for (at, value) in [(cursor_at, 1), (matrix_at - 14, 2), (matrix_at - 1, 2)] {
        let mut bad = body.clone();
        bad[at] = value;
        assert!(parse(&bad).is_none());
    }
    let mut bad = body.clone();
    bad[matrix_at..matrix_at + 8].copy_from_slice(&2.0_f64.to_le_bytes());
    assert!(parse(&bad).is_none());
    let mut bad = body;
    bad.push(0);
    assert!(parse(&bad).is_none());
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
            id: format!("f3d:model:occurrence#{i}").try_into().unwrap(),
            prototype: "f3d:model:definition#test".to_owned().try_into().unwrap(),
            transform: Some(Transform::identity()),
            suppressed: None,
            visible: None,
            excluded_from_bom: None,
            representation: None,
            overrides: Vec::new(),
            name: None,
            native_ref: cadmpeg_ir::native::native_record_id(key.clone()),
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
    let refs = ir
        .native
        .namespace_any("f3d")
        .unwrap()
        .arena_as::<XrefReference>("xref_references")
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
fn a_registered_pose_keeps_the_version_of_its_table() {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    for version in [0, 1, 2, 3] {
        let mut table = OperationTables::default();
        let prefix = if version == 0 { 2 } else { 6 };
        register(
            &ctx,
            &mut table,
            "Design/BulkStream.dat",
            &frame(prefix, true),
            Some(version),
        )
        .unwrap();
        let versions = table
            .poses
            .values()
            .map(|pose| pose.as_ref().and_then(|pose| pose.table_version))
            .collect::<Vec<_>>();
        assert_eq!(versions, [Some(version)]);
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
fn operation_pose_registration_refuses_other_versions_and_duplicate_targets() {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let stream = "Design/BulkStream.dat";
    for version in [None, Some(0), Some(5)] {
        let mut table = OperationTables::default();
        register(&ctx, &mut table, stream, &frame(6, true), version).unwrap();
        assert!(table.poses.is_empty());
        assert_eq!(table.native, 1);
    }
    for version in [1, 2, 3] {
        let mut table = OperationTables::default();
        register(&ctx, &mut table, stream, &frame(2, true), Some(version)).unwrap();
        assert!(table.poses.is_empty());
        assert_eq!(table.native, 1);
    }
    for version in [0, 1, 2, 3] {
        let mut table = OperationTables::default();
        let prefix = if version == 0 { 2 } else { 6 };
        register(
            &ctx,
            &mut table,
            stream,
            &frame(prefix, true),
            Some(version),
        )
        .unwrap();
        assert_eq!(table.poses.values().filter(|p| p.is_some()).count(), 1);
        register(
            &ctx,
            &mut table,
            stream,
            &frame(prefix, false),
            Some(version),
        )
        .unwrap();
        assert!(table.poses.values().all(Option::is_none));
        assert_eq!(table.native, 2);
    }
}

#[test]
fn operation_pose_uses_one_matrix_even_inside_the_agreement_tolerance() {
    let (mut ir, poses) = model();
    for (i, o) in ir.model.occurrences.iter_mut().enumerate() {
        o.transform = Transform::affine([
            [1.0, 0.0, 0.0, if i == 0 { 10.0 } else { 10.0 + 1.0e-13 }],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ]);
    }
    let mut losses = Vec::new();
    assert_eq!(
        project(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            &mut ir,
            &poses,
            &BTreeSet::new(),
            &mut losses
        )
        .unwrap(),
        0
    );
    assert_eq!(
        ir.model.occurrences[0].transform,
        ir.model.occurrences[1].transform
    );
    assert_eq!(
        ir.model.occurrences[0].transform.unwrap().rows()[0][3],
        10.0
    );
}

#[test]
fn operation_pose_reads_typed_local_tables_without_a_redirections_entry() {
    use std::io::{Cursor, Write};
    for version in [0, 3, 4] {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let options = cadmpeg_container::member_options(zip::CompressionMethod::Stored);
        crate::test_support::manifest_fixture::write_synthetic_manifests(&mut zip, options);
        let mut body = frame(2, true);
        body[4..7].copy_from_slice(if version == 0 { b"256" } else { b"bad" });
        let meta = crate::test_support::streams_fixture::design_metastream_with_records(
            &[(TYPE_GUID, "", version, "Fusion", &[20])],
            &[(20, 0)],
        );
        for (name, bytes) in [("MetaStream.dat", meta), ("BulkStream.dat", body)] {
            zip.start_file(format!("FusionAssetName[Active]/Design1/{name}"), options)
                .unwrap();
            zip.write_all(&bytes).unwrap();
        }
        let bytes = zip.finish().unwrap().into_inner();
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let policy = cadmpeg_core::decode::DecodePolicy::default();
        let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
        let scan = crate::container::scan(&ctx, root).unwrap();
        let table = read(&ctx, &scan).unwrap();
        assert_eq!(table.poses.len(), usize::from(version == 0));
        assert_eq!(table.native, usize::from(version != 0));
        if version == 0 {
            assert_eq!(
                table
                    .poses
                    .values()
                    .next()
                    .unwrap()
                    .as_ref()
                    .unwrap()
                    .matrix[0][3],
                1.0
            );
        }
    }
}

#[test]
fn operation_pose_requires_the_selected_source_root_frame() {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let stream = "Design/BulkStream.dat";
    let scope = crate::ids::native_scope(stream);
    for root in [Some(3), Some(4), None] {
        let mut table = OperationTables::default();
        register(&ctx, &mut table, stream, &frame(2, true), Some(0)).unwrap();
        let roots = root
            .map(|root| BTreeMap::from([(scope.clone(), root)]))
            .unwrap_or_default();
        let mut losses = Vec::new();
        bind_source_roots(&mut table, &roots, &mut losses);
        assert_eq!(table.poses.values().any(Option::is_some), root == Some(3));
        assert_eq!(losses.is_empty(), root == Some(3));
        assert!(losses
            .iter()
            .all(|loss| loss.code == F3dLossCode::OperationPoseNative.kind()));
    }
}

#[test]
fn a_superseded_own_path_admits_only_the_table_of_the_present_chain() {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let token = cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec);
    let stream = "Design/BulkStream.dat";
    let mut own_rows = IDENTITY_ROWS;
    own_rows[0][3] = 6.0;
    let below = Some(12);
    // The owner chains of own paths, whether an own path names the placement
    // alone, the owner that holds occurrence 10, the entity that its placement
    // states, whether it stands at the pose of its own path, the path of the
    // one table, and whether the table poses it.
    for (chains, alone, holder, stated, posed, path, applies) in [
        (&[][..], false, below, None, false, &[10][..], false),
        (&[13], false, below, None, false, &[10], false),
        (&[13], false, below, None, false, &[12, 10], true),
        (&[12], false, below, None, false, &[12, 10], false),
        (&[12], false, below, None, false, &[10], false),
        (&[], true, below, None, false, &[10], false),
        (&[], true, below, None, false, &[12, 10], true),
        // At the document root. Entity 50 is the root component.
        (&[], true, None, Some(50), false, &[10], false),
        (&[12], false, None, Some(50), true, &[10], true),
        (&[12], false, None, Some(51), true, &[10], false),
        (&[12], false, None, None, true, &[10], false),
        // No path is selected among these, and the placement matrix stays.
        (&[12], true, None, None, false, &[10], true),
        (&[12], true, None, None, true, &[10], true),
        (&[12, 13], false, None, Some(51), false, &[10], true),
    ] {
        let case = format!("{chains:?} {alone} {holder:?} {stated:?} {posed} {path:?}");
        let (mut ir, _) = model();
        ir.model.occurrences.truncate(1);
        let mut inner = reference();
        inner.placement_source.as_mut().unwrap().owner =
            stated.map(|target| crate::records::xref::XrefLocalOwner {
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
        inner.current_pose = alone.then(|| crate::records::xref::XrefCurrentPose {
            carrier_record_index: 41,
            frame_bytes: Vec::new().into(),
            transform: None,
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
        assert_eq!(table.native, 0, "{case}");
        let roots = BTreeMap::from([(
            crate::ids::native_scope(stream),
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
        // The path of the table omits the containing occurrence.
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
    let mut refs = ir
        .native
        .namespace_any("f3d")
        .unwrap()
        .arena_as::<XrefReference>("xref_references")
        .unwrap();
    let definition = refs[0].operation_pose.clone().unwrap();
    assert!(refs[0].current_pose.is_none());
    assert!(reference_matches(&refs[0]));
    refs[0].current_pose = Some(crate::records::xref::XrefCurrentPose {
        carrier_record_index: definition.carrier_record_index,
        frame_bytes: definition.frame_bytes,
        transform: definition.transform,
        superseded: false,
    });
    assert!(!crate::xref::current_pose_matches(&refs[0]));
}

#[test]
fn operation_pose_keeps_an_agreeing_carrier_constraint_and_its_native_evidence() {
    let (mut ir, poses) = model();
    for occurrence in &mut ir.model.occurrences {
        occurrence.transform = Some(
            crate::design::components::neutral_transform(poses.values().next().unwrap().matrix)
                .unwrap(),
        );
    }
    let protected = BTreeSet::from([ir.model.occurrences[0].id.clone()]);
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
    let refs = ir
        .native
        .namespace_any("f3d")
        .unwrap()
        .arena_as::<XrefReference>("xref_references")
        .unwrap();
    assert!(refs[0].operation_pose.is_some());
    assert!(losses
        .iter()
        .all(|loss| loss.code != F3dLossCode::OperationPoseDisagrees.kind()));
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
    let mut refs = ir
        .native
        .namespace_any("f3d")
        .unwrap()
        .arena_as::<XrefReference>("xref_references")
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

#[test]
fn inline_types_preserve_direct_table_fields() {
    for prefix in [2, 6] {
        for explicit in [false, true] {
            let plain = frame(prefix, explicit);
            let mut typed = plain.clone();
            let path_at = header::LEN + 4 + prefix + 8;
            let root_at = path_at + 11;
            let operation_at = root_at + 11 + 8 + 2;
            for (at, guid) in [
                (operation_at, TYPE_GUID),
                (root_at, ROOT_COMPONENT_TYPE_GUID),
                (path_at, super::super::OCCURRENCE_PLACEMENT_TYPE_GUID),
            ] {
                let mut inline = 36_u32.to_le_bytes().to_vec();
                inline.extend(guid.as_bytes());
                typed.splice(at + 9..at + 9, inline);
            }
            assert_eq!(parse(&typed), parse(&plain));
            assert!(parse(&typed).is_some());
        }
    }
}

#[test]
fn direct_table_targets_follow_the_zero_run_of_each_version() {
    let two = frame(2, true);
    let six = frame(6, false);
    assert_eq!(
        direct_table_targets([(0, two.as_slice())]),
        std::collections::HashSet::from([10])
    );
    for version in 1..=3 {
        assert_eq!(
            direct_table_targets([(version, six.as_slice())]),
            std::collections::HashSet::from([10])
        );
        assert!(direct_table_targets([(version, two.as_slice())]).is_empty());
    }
    let four = path_ordinal_frame(&[10], 1, &[1]);
    assert_eq!(
        direct_table_targets([(4, four.as_slice())]),
        std::collections::HashSet::from([10])
    );
    // Version 4 can omit the path-ordinal field, which no earlier version stores.
    assert_eq!(
        direct_table_targets([(4, six.as_slice())]),
        std::collections::HashSet::from([10])
    );
    assert!(direct_table_targets([(3, four.as_slice())]).is_empty());
    assert!(direct_table_targets([(0, six.as_slice()), (5, six.as_slice())]).is_empty());
}

fn multi_path_frame(prefix: usize, path: &[u64], x_cm: f64, removed_tail: bool) -> Vec<u8> {
    let mut body = table_head(prefix, path);
    body.extend(local_reference(3));
    body.extend(0_u32.to_le_bytes());
    body.extend(1_u32.to_le_bytes());
    body.extend(if removed_tail { [1, 1] } else { [1, 0] });
    body.extend(local_reference(30));
    if removed_tail {
        body.push(1);
    } else {
        body.push(0);
        let mut matrix = IDENTITY_ROWS;
        matrix[0][3] = x_cm;
        for value in matrix.into_iter().flatten() {
            body.extend(value.to_le_bytes());
        }
    }
    body
}

#[test]
fn version_0_to_3_multi_reference_paths_pose_occurrences_and_drop_removed_tails() {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    for version in [0_u32, 1, 2, 3] {
        let prefix = if version == 0 { 2 } else { 6 };
        let body = multi_path_frame(prefix, &[12, 10], 2.5, false);
        let parsed = parse(&body).expect("multi-ref operation table");
        assert_eq!(parsed.target_record_index, 10);
        assert_eq!(parsed.path_record_indices, vec![12, 10]);

        let removed = multi_path_frame(prefix, &[12, 10], 0.0, true);
        assert!(parse(&removed).is_none());
        let mut table = OperationTables::default();
        register(
            &ctx,
            &mut table,
            "Design/BulkStream.dat",
            &removed,
            Some(version),
        )
        .unwrap();
        assert!(table.poses.is_empty());
        assert_eq!(table.native, 0);

        register(
            &ctx,
            &mut table,
            "Design/BulkStream.dat",
            &body,
            Some(version),
        )
        .unwrap();
        assert_eq!(table.poses.len(), 1);
    }

    let (mut ir, _) = model();
    ir.model.occurrences.truncate(1);
    let mut outer = ir.model.occurrences[0].clone();
    outer.id = "f3d:model:occurrence#outer".try_into().unwrap();
    outer.transform = Transform::affine([
        [1.0, 0.0, 0.0, 40.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ]);
    let mut outer_reference = reference();
    outer_reference.id = "f3d:xref:reference#1-occurrence-1".into();
    outer_reference.ordinal = 1;
    outer_reference.occurrence_ordinal = 1;
    outer_reference
        .placement_source
        .as_mut()
        .unwrap()
        .carrier_record_index = 12;
    outer.native_ref = cadmpeg_ir::native::native_record_id(&outer_reference.id);
    ir.model.occurrences.push(outer);
    let inner_reference = reference();
    ir.native
        .namespace_any_mut(cadmpeg_ir::codec_id!("f3d"))
        .set_arena(
            &ctx,
            "xref_references",
            &[inner_reference.clone(), outer_reference],
        )
        .unwrap();
    let mut occurrences = ir.model.occurrences.clone();
    ir.model.product_definitions = crate::tree::owned_by(&mut occurrences, &[Some(1), None]);
    ir.model.occurrences = occurrences;

    let mut table = OperationTables::default();
    let stale = multi_path_frame(6, &[99, 10], 9.0, false);
    let live = multi_path_frame(6, &[12, 10], 2.5, false);
    register(&ctx, &mut table, "Design/BulkStream.dat", &stale, Some(2)).unwrap();
    register(&ctx, &mut table, "Design/BulkStream.dat", &live, Some(2)).unwrap();
    assert_eq!(table.poses.len(), 2);
    let pose = table
        .poses
        .get(&(
            crate::ids::native_scope("Design/BulkStream.dat"),
            vec![12, 10],
        ))
        .unwrap()
        .as_ref()
        .unwrap()
        .clone();
    let poses = BTreeMap::from([(inner_reference.id, pose)]);
    project(&ctx, &mut ir, &poses, &BTreeSet::new(), &mut Vec::new()).unwrap();
    assert!((ir.model.occurrences[0].transform.unwrap().rows()[0][3] + 15.0).abs() < 1e-9);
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
        table.native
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

/// A containing chain, outermost first: the record index of each occurrence and its
/// stored placement in millimetres. The operation table of the last one has the version
/// `version` and `world` (centimetres) as its final matrix.
fn project_chain(
    chain: &[(u64, [[f64; 4]; 3])],
    version: u32,
    world: [[f64; 4]; 4],
) -> (Vec<Transform>, Vec<cadmpeg_ir::report::loss::LossNote>) {
    project_table(chain, version, 2, [1, 0], world)
}

/// A table with `entries` equal entries, the last with `final_flags`.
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
        // The record stores a proper transform; a mirrored placement has none.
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

/// A quarter turn about Z, then a translation of (100, 0, 0) mm.
const TURNED: [[f64; 4]; 3] = [
    [0.0, -1.0, 0.0, 100.0],
    [1.0, 0.0, 0.0, 0.0],
    [0.0, 0.0, 1.0, 0.0],
];

const fn shifted(x: f64, y: f64, z: f64) -> [[f64; 4]; 3] {
    [[1.0, 0.0, 0.0, x], [0.0, 1.0, 0.0, y], [0.0, 0.0, 1.0, z]]
}

/// `TURNED` takes the point (0, 30, 0) to (70, 0, 0).
const TURNED_30: [[f64; 4]; 4] = [
    [0.0, -1.0, 0.0, 7.0],
    [1.0, 0.0, 0.0, 0.0],
    [0.0, 0.0, 1.0, 0.0],
    [0.0, 0.0, 0.0, 1.0],
];

#[test]
fn a_nested_occurrence_keeps_its_placement_when_the_outer_occurrence_moves() {
    for version in 0..=4 {
        let (placed, losses) = project_chain(
            &[(12, TURNED), (10, shifted(0.0, 30.0, 0.0))],
            version,
            TURNED_30,
        );
        assert_rows(placed[0], TURNED);
        assert_rows(placed[1], shifted(0.0, 30.0, 0.0));
        assert_eq!(frame_assumed(&losses), 0, "version {version}");
    }
}

#[test]
fn a_three_reference_path_gives_a_pose_in_the_root_component_frame() {
    // (0, 30, 0) + (0, 0, 7) under the quarter turn is (70, 0, 7).
    let mut world = TURNED_30;
    world[2][3] = 0.7;
    let (placed, losses) = project_chain(
        &[
            (12, TURNED),
            (11, shifted(0.0, 30.0, 0.0)),
            (10, shifted(0.0, 0.0, 7.0)),
        ],
        1,
        world,
    );
    assert_rows(placed[0], TURNED);
    assert_rows(placed[1], shifted(0.0, 30.0, 0.0));
    assert_rows(placed[2], shifted(0.0, 0.0, 7.0));
    assert_eq!(frame_assumed(&losses), 0);
}

#[test]
fn a_nested_pose_that_the_stored_placement_does_not_confirm_charges_an_unsettled_frame() {
    // World (70, 0, 0) under the quarter turn stands at (0, 30, 0) in the outer
    // occurrence, whose component stores (0, 5, 0).
    let moved = [(12, TURNED), (10, shifted(0.0, 5.0, 0.0))];
    // The table repeats the stored placement of an occurrence whose outer one moved.
    let repeated = [
        (12, shifted(100.0, 0.0, 0.0)),
        (10, shifted(0.0, 30.0, 0.0)),
    ];
    let mut stored = IDENTITY_ROWS;
    stored[1][3] = 3.0;
    for (version, charged) in [(0, 1), (1, 0), (2, 0), (3, 1), (4, 0)] {
        let (placed, losses) = project_chain(&moved, version, TURNED_30);
        assert_rows(placed[1], shifted(0.0, 30.0, 0.0));
        assert_eq!(frame_assumed(&losses), charged, "version {version}");
        let (placed, losses) = project_chain(&repeated, version, stored);
        assert_rows(placed[1], shifted(-100.0, 30.0, 0.0));
        assert_eq!(frame_assumed(&losses), charged, "version {version}");
    }
    // Both frames are the same while the outer occurrence stands at identity, and a
    // one-reference path names no containing occurrence.
    for chain in [
        &[(12, shifted(0.0, 0.0, 0.0)), (10, shifted(0.0, 5.0, 0.0))][..],
        &[(10, shifted(0.0, 5.0, 0.0))],
    ] {
        let (_, losses) = project_chain(chain, 3, TURNED_30);
        assert_eq!(frame_assumed(&losses), 0);
    }
}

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
        // The stored placement (0, 5, 0) of the last occurrence differs from the one
        // that the pose gives.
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
fn a_version_4_table_without_a_cross_segment_reference_has_no_settled_form() {
    let path = [12, 10];
    let mut pose = model().1.into_values().next().unwrap();
    pose.table_version = Some(4);
    pose.path_ordinal = Some(1);
    pose.frame = entry_frame(4, &path, 2, [1, 0], TURNED_30);
    assert!(pose.has_settled_form());
    let reference = cross_segment_reference();
    let at = pose
        .frame
        .windows(reference.len())
        .position(|bytes| bytes == reference)
        .unwrap();
    pose.frame.drain(at..at + reference.len());
    assert!(parse(&pose.frame).is_some());
    assert!(!pose.has_settled_form());
}

#[test]
fn a_mirrored_outer_occurrence_gives_its_mirrored_inner_placement() {
    // The outer placement takes x to 100 - x and the inner one takes x to -x, so the
    // inner occurrence stands unmirrored at (100, 30, 0).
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
fn a_partial_path_under_a_component_placed_twice_keeps_the_stored_pose() {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let (mut ir, poses) = model();
    let template = ir.model.occurrences[0].clone();
    let mut references = Vec::new();
    for (at, record) in [10, 11, 12, 13].into_iter().enumerate() {
        let mut reference = reference();
        reference.id = format!("f3d:xref:reference#{at}-occurrence-0");
        reference
            .placement_source
            .as_mut()
            .unwrap()
            .carrier_record_index = record;
        references.push(reference);
    }
    // Two instances of 11 > 10, one below 12 and one below 13.
    ir.model.occurrences = [
        (0, 0.0),
        (0, 0.0),
        (1, 0.0),
        (1, 0.0),
        (2, 100.0),
        (3, 200.0),
    ]
    .into_iter()
    .enumerate()
    .map(|(at, (reference, x)): (usize, (usize, f64))| {
        let mut occurrence = template.clone();
        occurrence.id = format!("f3d:model:occurrence#{at}").try_into().unwrap();
        occurrence.transform = Transform::affine(shifted(x, 0.0, 0.0));
        occurrence.native_ref = cadmpeg_ir::native::native_record_id(&references[reference].id);
        occurrence
    })
    .collect();
    ir.model.product_definitions = crate::tree::owned_by(
        &mut ir.model.occurrences,
        &[Some(2), Some(3), Some(4), Some(5), None, None],
    );
    ir.native
        .namespace_any_mut(cadmpeg_ir::codec_id!("f3d"))
        .set_arena(&ctx, "xref_references", &references)
        .unwrap();
    let before = ir.model.occurrences.clone();
    let mut pose = poses.into_values().next().unwrap();
    pose.path_record_indices = vec![11, 10];
    pose.outer_record_index = Some(11);
    let poses = BTreeMap::from([(references[0].id.clone(), pose)]);
    let mut losses = Vec::new();
    project(&ctx, &mut ir, &poses, &BTreeSet::new(), &mut losses).unwrap();
    assert_eq!(ir.model.occurrences, before);
    assert_eq!(losses.len(), 1);
    assert_eq!(losses[0].code, F3dLossCode::OperationPoseDisagrees.kind());
}
