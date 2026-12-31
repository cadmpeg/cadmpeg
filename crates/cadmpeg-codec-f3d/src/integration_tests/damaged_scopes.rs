// SPDX-License-Identifier: Apache-2.0
//! CC0 Fusion saves with one damaged field. The scope of the field stays, and
//! the decode reports what it gives up.

use crate::loss::F3dLossCode;
use crate::test_support::native_fixture::{decode_full, f3d_native};
use cadmpeg_f3d_native::native::F3dNative;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_ir::report::loss::LossNote;

const DESIGN: &str = "FusionAssetName[Active]/FusionDesignSegmentType1/BulkStream.dat";

fn read(archive: &[u8]) -> (F3dNative, Vec<LossNote>) {
    let result = decode_full(archive);
    (f3d_native(result.ir()), result.report().losses.clone())
}

fn damaged(archive: &[u8], at: u64, value: &[u8]) -> (F3dNative, Vec<LossNote>) {
    damaged_member(archive, DESIGN, at, value)
}

fn damaged_member(
    archive: &[u8],
    member: &str,
    at: u64,
    value: &[u8],
) -> (F3dNative, Vec<LossNote>) {
    let at = usize::try_from(at).unwrap();
    read(&crate::test_support::zip_fixture::with_member(
        archive,
        member,
        |payload| {
            let mut edited = payload.to_vec();
            assert_ne!(edited[at..at + value.len()], *value);
            edited[at..at + value.len()].copy_from_slice(value);
            edited
        },
    ))
}

fn scope<'a>(native: &'a F3dNative, kind: &str) -> Option<&'a DesignParameterScope> {
    native
        .design_parameter_scopes
        .iter()
        .find(|scope| scope.kind_name() == kind)
}

fn reports(losses: &[LossNote], code: F3dLossCode) -> bool {
    losses.iter().any(|loss| loss.code == code.kind())
}

#[test]
fn a_mirror_without_a_readable_count_keeps_its_plane_and_its_seeds() {
    let archive = include_bytes!("../../../../corpus/f3d/mirror_body_root_plane.f3d");
    let (native, _) = read(archive);
    let stored = scope(&native, "Mirror")
        .and_then(DesignParameterScope::mirror_construction)
        .expect("a mirror");
    let count = stored.count_record_index.as_ref().expect("a count");
    let (native, losses) = damaged(archive, count.offset, &3.0_f64.to_le_bytes());
    let kept = scope(&native, "Mirror")
        .and_then(DesignParameterScope::mirror_construction)
        .expect("the mirror without its count");
    assert!(kept.count_record_index.is_none());
    assert_eq!(kept.seed_group_record_index, stored.seed_group_record_index);
    assert_eq!(
        kept.plane_group_record_index,
        stored.plane_group_record_index
    );
    assert_eq!(kept.plane_frame, stored.plane_frame);
    assert_eq!(kept.stitch_tolerance, stored.stitch_tolerance);
    assert!(losses.iter().any(|loss| loss.message.contains("the count")));
}

#[test]
fn a_stitch_with_an_unreadable_tolerance_stays_on_the_timeline() {
    let archive = include_bytes!("../../../../corpus/f3d/stitch_closed_box.f3d");
    let (native, _) = read(archive);
    let stored = scope(&native, "SurfaceStitch").expect("a stitch");
    let operation = stored.surface_stitch_operation().expect("its operation");
    let (native, _) = damaged(archive, operation.gap_tolerance_offset, &[0; 8]);
    let kept = scope(&native, "SurfaceStitch").expect("the stitch");
    assert_eq!(kept.surface_stitch_operation(), None);
    assert_eq!(kept.reference_members(), stored.reference_members());
}

#[test]
fn a_feature_record_without_a_scope_frame_is_reported() {
    let archive = include_bytes!("../../../../corpus/f3d/stitch_closed_box.f3d");
    let (native, losses) = read(archive);
    let code = F3dLossCode::FeatureScopeEnvelopeUnparsed;
    assert!(!reports(&losses, code), "{losses:#?}");
    let at = scope(&native, "SurfaceStitch")
        .expect("a stitch")
        .reference_count_offset();
    let (native, losses) = damaged(archive, at, &u32::MAX.to_le_bytes());
    assert!(scope(&native, "SurfaceStitch").is_none());
    assert!(reports(&losses, code), "{losses:#?}");
}

#[test]
fn a_paste_object_with_a_read_scope_is_not_reported_and_each_unread_scope_is() {
    let archive = include_bytes!("../../../../corpus/f3d/cut_paste_body_into_component.f3d");
    let code = F3dLossCode::FeatureScopeEnvelopeUnparsed;
    let (native, losses) = read(archive);
    assert!(!reports(&losses, code), "{losses:#?}");
    for kind in ["RemoveBody", "Extrude", "Sketch", "Base Feature"] {
        let count = |native: &F3dNative| {
            let scopes = native.design_parameter_scopes.iter();
            scopes.filter(|scope| scope.kind_name() == kind).count()
        };
        let at = scope(&native, kind).expect(kind).reference_count_offset();
        let (damaged, losses) = damaged(archive, at, &u32::MAX.to_le_bytes());
        assert_eq!(count(&damaged) + 1, count(&native), "{kind}");
        assert!(reports(&losses, code), "{kind} {losses:#?}");
    }
}

/// Each family of unread records has a loss of its own.
#[test]
fn a_removal_scope_of_a_moved_body_is_read_with_the_object_that_names_it() {
    let moves = include_bytes!("../../../../corpus/f3d/joint_record_freedom_lanes.f3d");
    let linked = include_bytes!("../../../../corpus/f3d/hidden_part_in_linked_design.f3z");
    let code = F3dLossCode::FeatureScopeEnvelopeUnparsed.kind();
    let count = |losses: &[LossNote]| losses.iter().filter(|loss| loss.code == code).count();
    let (native, losses) = read(moves);
    assert_eq!(count(&losses), 0, "{losses:#?}");
    let (_, losses) = read(linked);
    assert_eq!(count(&losses), 0, "{losses:#?}");
    let owned = scope(&native, "Base Feature").expect("the scope of an object");
    let at = owned.reference_count_offset();
    let (_, losses) = damaged(moves, at, &u32::MAX.to_le_bytes());
    assert_eq!(count(&losses), 2, "{losses:#?}");
}

#[test]
fn a_feature_record_without_a_paired_header_is_reported() {
    let archive = include_bytes!("../../../../corpus/f3d/stitch_closed_box.f3d");
    let (native, _) = read(archive);
    let at = scope(&native, "SurfaceStitch")
        .expect("a stitch")
        .paired_byte_offset();
    let (native, losses) = damaged(archive, at, &0_u32.to_le_bytes());
    assert!(scope(&native, "SurfaceStitch").is_none());
    let code = F3dLossCode::FeatureScopeEnvelopeUnparsed;
    assert!(reports(&losses, code), "{losses:#?}");
}

#[test]
fn a_sketch_scope_that_names_no_entity_is_reported() {
    let archive = include_bytes!("../../../../corpus/f3d/sketch_origins.f3d");
    let (native, _) = read(archive);
    let count = native.design_sketch_placements.len();
    let (entity_at, matrix_at) = native
        .design_parameter_scopes
        .iter()
        .find_map(|scope| {
            let entity = scope.sketch_entity()?;
            let placement = native
                .design_sketch_placements
                .iter()
                .find(|placement| placement.entity_id == entity.entity_id)?;
            Some((
                entity.entity_reference_offset,
                placement.transform_offset()?,
            ))
        })
        .expect("a sketch scope with a stored matrix");
    let (native, losses) = read(&crate::test_support::zip_fixture::with_member(
        archive,
        DESIGN,
        |payload| {
            let mut edited = payload.to_vec();
            let entity_at = usize::try_from(entity_at).unwrap();
            let matrix_at = usize::try_from(matrix_at).unwrap();
            edited[entity_at..entity_at + 4].copy_from_slice(&0x00fe_dcba_u32.to_le_bytes());
            edited[matrix_at..matrix_at + 8].copy_from_slice(&f64::NAN.to_le_bytes());
            edited
        },
    ));
    assert_eq!(native.design_sketch_placements.len() + 1, count);
    let code = F3dLossCode::SketchPlacementUnprojected;
    assert!(reports(&losses, code), "{losses:#?}");
}

/// The native records of `archive` with a second frame of `record` at the end
/// of the design stream. A header of the last record index stands before it,
/// because a stream ends where its record indices start again.
fn with_repeated_record(archive: &[u8], record: u32) -> F3dNative {
    let edited = crate::test_support::zip_fixture::with_member(archive, DESIGN, |payload| {
        let records = crate::design::test_support::indexed_record_offsets_for_test(payload);
        let (start, end) = records.frames(record).next().map_or_else(
            || {
                let start = *records.offsets(record).first().expect("a record");
                let end = records.next_offset(start + 1).unwrap_or(payload.len());
                (start, end)
            },
            |(start, paired)| (start, paired + 11),
        );
        let last = [&[3, 0, 0, 0][..], b"999", &u32::MAX.to_le_bytes()].concat();
        [payload, &last, &payload[start..end]].concat()
    });
    read(&edited).0
}

#[test]
fn a_circular_pattern_takes_no_axis_entity_from_a_repeated_selector() {
    let archive = include_bytes!("../../../../corpus/f3d/circular_axis_sketch_arc.f3d");
    let construction = |native: &F3dNative| {
        native
            .design_parameter_scopes
            .iter()
            .find_map(DesignParameterScope::circular_pattern_construction)
            .expect("a circular pattern")
            .clone()
    };
    let stored = construction(&read(archive).0);
    assert!(stored.axis_entity.is_some());
    let kept = construction(&with_repeated_record(
        archive,
        stored.selection_record_index,
    ));
    assert_eq!(kept.axis, stored.axis);
    assert_eq!(kept.axis_entity, None);
}

#[test]
fn a_pattern_direction_takes_no_identity_from_a_repeated_selector() {
    let archive = include_bytes!("../../../../corpus/f3d/optimized_symmetric_pattern.f3d");
    let direction = |native: &F3dNative| {
        native
            .design_parameter_scopes
            .iter()
            .find_map(DesignParameterScope::rectangular_pattern_construction)
            .and_then(|construction| construction.directions().first())
            .copied()
            .expect("a pattern direction")
    };
    let stored = direction(&read(archive).0);
    assert!(stored.selection_entity.is_some());
    let kept = direction(&with_repeated_record(
        archive,
        stored.selection_record_index,
    ));
    assert_eq!(kept.selection_entity, None);
}

/// The record index of the indexed header that stands last before `offset` of
/// the design stream of `archive`.
fn record_holding(archive: &[u8], offset: u64) -> u32 {
    let found = std::cell::Cell::new(None);
    crate::test_support::zip_fixture::with_member(archive, DESIGN, |payload| {
        let header = payload[..usize::try_from(offset).unwrap()]
            .windows(11)
            .rfind(|header| {
                header.starts_with(&[3, 0, 0, 0]) && header[4..7].iter().all(u8::is_ascii_digit)
            })
            .expect("a record header");
        found.set(Some(u32::from_le_bytes(header[7..11].try_into().unwrap())));
        payload.to_vec()
    });
    found.get().expect("a design stream")
}

#[test]
fn a_mirror_takes_no_plane_frame_from_a_repeated_record() {
    let archive = include_bytes!("../../../../corpus/f3d/mirror_body_root_plane.f3d");
    let frame = |native: &F3dNative| {
        native
            .design_parameter_scopes
            .iter()
            .filter_map(DesignParameterScope::mirror_construction)
            .find_map(|construction| construction.plane_frame)
    };
    let stored = frame(&read(archive).0).expect("a mirror plane frame");
    let kept = frame(&with_repeated_record(archive, stored.record_index));
    assert_eq!(kept, None);
}

#[test]
fn a_mirror_takes_no_combine_flag_from_repeated_settings() {
    let archive = include_bytes!("../../../../corpus/f3d/mirror_body_combine.f3d");
    let combine = |native: &F3dNative| {
        native
            .design_parameter_scopes
            .iter()
            .filter_map(DesignParameterScope::mirror_construction)
            .find_map(|construction| construction.combine)
    };
    let stored = combine(&read(archive).0).expect("a combine flag");
    let settings = record_holding(archive, stored.offset);
    assert_eq!(combine(&with_repeated_record(archive, settings)), None);
}

#[test]
fn an_as_built_joint_takes_no_code_from_a_repeated_joint_record() {
    let archive = include_bytes!("../../../../corpus/f3d/as_built_rigid_joint.f3d");
    let code = |native: &F3dNative| {
        native
            .design_parameter_scopes
            .iter()
            .find_map(|scope| scope.assembly_alignment()?.joint_code)
    };
    let stored = code(&read(archive).0).expect("a joint code");
    let joint = record_holding(archive, stored.offset);
    assert_eq!(code(&with_repeated_record(archive, joint)), None);
}

#[test]
fn a_sketch_scope_without_a_readable_placement_is_reported() {
    let archive = include_bytes!("../../../../corpus/f3d/sketch_origins.f3d");
    let (native, losses) = read(archive);
    let code = F3dLossCode::SketchPlacementUnprojected;
    assert!(!reports(&losses, code), "{losses:#?}");
    let placement = native
        .design_sketch_placements
        .iter()
        .find(|placement| placement.transform_offset().is_some())
        .expect("a stored sketch matrix");
    let count = native.design_sketch_placements.len();
    let (native, losses) = damaged(
        archive,
        placement.transform_offset().unwrap(),
        &f64::NAN.to_le_bytes(),
    );
    assert_eq!(native.design_sketch_placements.len() + 1, count);
    assert!(reports(&losses, code), "{losses:#?}");
}

#[test]
fn a_class_tag_inside_another_record_is_no_unread_feature() {
    const UNREGISTERED: u32 = 0x00fe_dcba;
    let archive = include_bytes!("../../../../corpus/f3d/timeline_position_suppressed.f3d");
    let (native, losses) = read(archive);
    let code = F3dLossCode::PositionEnvelopeUnparsed;
    assert!(!reports(&losses, code), "{losses:#?}");
    let at = usize::try_from(
        scope(&native, "Position")
            .expect("a position")
            .byte_offset(),
    );
    let at = at.unwrap();
    let (kept, losses) = read(&crate::test_support::zip_fixture::with_member(
        archive,
        DESIGN,
        |payload| {
            let mut edited = payload.to_vec();
            for _ in 0..2 {
                edited.extend(&payload[at..at + 7]);
                edited.extend(UNREGISTERED.to_le_bytes());
                edited.extend([0; 21]);
            }
            edited
        },
    ));
    assert!(scope(&kept, "Position").is_some());
    assert!(!reports(&losses, code), "{losses:#?}");
}

/// A copy of a stitch record after it has another ordinal, and the index names
/// neither.
#[test]
fn a_record_with_two_envelopes_that_nothing_selects_keeps_the_later() {
    use crate::test_support::zip_fixture::{with_member, with_scan};
    use cadmpeg_core::decode::u64_from_index;
    const INDEX: &str = "FusionAssetName[Active]/FusionDesignSegmentType1/MetaStream.dat";
    let archive = include_bytes!("../../../../corpus/f3d/stitch_closed_box.f3d");
    let (native, losses) = read(archive);
    let code = F3dLossCode::FeatureScopeEnvelopeSuperseded;
    assert!(!reports(&losses, code), "{losses:#?}");
    let stored = scope(&native, "SurfaceStitch").expect("a stitch").clone();
    let entity = u64::from(stored.record_index);
    let start = usize::try_from(stored.byte_offset()).unwrap();
    let ordinal = usize::try_from(stored.feature_ordinal_offset()).unwrap() - start;
    let (end, length) = with_scan(archive, |scan| {
        let index = scan.parsed_metastream(INDEX).unwrap();
        let mut rows = index.records.iter();
        assert!(rows.any(|row| row.entity_id == entity && row.bulk_offset == stored.byte_offset()));
        let end = usize::try_from(rows.next().unwrap().bulk_offset).unwrap();
        (end, scan.entry_bytes(DESIGN).unwrap().len())
    });
    let repeated = with_member(archive, DESIGN, |payload| {
        let mut copy = payload[start..end].to_vec();
        copy[ordinal..ordinal + 4].copy_from_slice(&7_u32.to_le_bytes());
        [&payload[..end], &copy, &payload[end..]].concat()
    });
    let row = |offset| [entity.to_le_bytes(), u64_from_index(offset).to_le_bytes()].concat();
    let unnamed = with_member(&repeated, INDEX, |payload| {
        let mut edited = crate::metastream::relocate_records(payload, INDEX, length, |offset| {
            let shift = if offset < u64_from_index(end) {
                0
            } else {
                end - start
            };
            Some(offset + u64_from_index(shift))
        })
        .unwrap();
        let at = edited.windows(16).position(|bytes| bytes == row(start));
        let at = at.expect("the index row of the stitch");
        edited[at..at + 16].copy_from_slice(&row(start + 1));
        edited
    });
    let (native, losses) = read(&unnamed);
    let kept = native.design_parameter_scopes.iter();
    let kept = kept.filter(|scope| scope.record_index == stored.record_index);
    let kept = kept.map(|scope| (scope.byte_offset(), scope.feature_ordinal.get()));
    assert_eq!(kept.collect::<Vec<_>>(), [(u64_from_index(end), 7)]);
    let named = losses.iter().filter(|loss| loss.code == code.kind());
    assert_eq!(named.count(), 1, "{losses:#?}");
}

#[test]
fn a_fillet_with_an_unread_set_list_reports_it_beside_its_radius_groups() {
    use crate::test_support::fillet_set_fixture::{f3d_with_fillet, Law, Set};
    let smbh = crate::test_support::smbh_geometry_fixture::synthetic_geometry_smbh();
    let archive = f3d_with_fillet(&smbh, &[Set::new(Law::Radius(0.2))]);
    let (native, losses) = read(&archive);
    let code = F3dLossCode::FeatureFilletSetListNative;
    assert!(!reports(&losses, code), "{losses:#?}");
    let prefix_zeros = scope(&native, "Fillet").expect("a fillet").byte_offset() + 11;
    let member = "FusionAssetName[Active]/Design1/BulkStream.dat";
    let (native, losses) = damaged_member(&archive, member, prefix_zeros, &[1]);
    let kept = scope(&native, "Fillet").expect("the fillet");
    assert!(kept.fillet_sets().is_none());
    assert!(!native.design_fillet_radius_groups.is_empty());
    assert!(reports(&losses, code), "{losses:#?}");
}

#[test]
fn a_shell_with_an_unread_wall_thickness_stays_a_shell() {
    use cadmpeg_f3d_native::records::feature::scope::DesignScopePayload;
    let archive = include_bytes!("../../../../corpus/f3d/shell_one_face.f3d");
    let thickness_offset = |native: &F3dNative| {
        scope(native, "Shell").and_then(|shell| match shell.payload() {
            DesignScopePayload::Shell(Some(operation)) => {
                cadmpeg_core::serde_erase::json::to_value(operation).unwrap()["thickness_offset"]
                    .as_u64()
            }
            _ => None,
        })
    };
    let at = thickness_offset(&read(archive).0).expect("a wall thickness");
    let (native, losses) = damaged(archive, at, &(-1.0_f64).to_le_bytes());
    let kept = scope(&native, "Shell").expect("the shell scope");
    assert!(matches!(kept.payload(), DesignScopePayload::Shell(Some(_))));
    let unresolved = F3dLossCode::FeatureShellThicknessUnresolved;
    assert!(reports(&losses, unresolved), "{losses:#?}");
}

#[test]
fn a_hole_with_an_unread_point_record_reports_it() {
    use cadmpeg_f3d_native::records::feature::scope::DesignScopePayload;
    let archive = include_bytes!("../../../../corpus/f3d/hole_on_edge_midpoint.f3d");
    let position = |native: &F3dNative| {
        scope(native, "Hole").and_then(|hole| match hole.payload() {
            DesignScopePayload::Hole(hole) => hole
                .point
                .as_ref()?
                .locations
                .first()
                .map(|location| location.position_offset),
            _ => None,
        })
    };
    let at = position(&read(archive).0).expect("a hole location");
    let (_, losses) = damaged(archive, at, &f64::NAN.to_le_bytes());
    let unread = F3dLossCode::FeatureHolePositionUnread;
    assert!(reports(&losses, unread), "{losses:#?}");
}
