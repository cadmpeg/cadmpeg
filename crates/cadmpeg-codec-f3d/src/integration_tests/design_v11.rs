// SPDX-License-Identifier: Apache-2.0
//! A decoded Fusion design states its timeline in the v11 design layer.

use crate::test_support::{lp_ascii, push_reference_u64};
use cadmpeg_ir::design::container::{Container, OrderedKind, Rollback};
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::refs::Member;
use cadmpeg_ir::report::check::Check;
use std::io::{Cursor, Read, Write};

/// A design whose one timeline item is a captured `Position`.
fn position_design() -> Vec<u8> {
    position_design_on(crate::test_support::assembly_fixture::f3d_without_brep(
        "assembly-design",
        "root.f3d",
        &[("part.f3d", crate::test_support::assembly_fixture::XREF_ROLE)],
    ))
}

/// The `position_design` streams added to the archive `base`.
fn position_design_on(base: Vec<u8>) -> Vec<u8> {
    timeline_design_on(base, &[500], &[], &[])
}

/// The `position_design` streams added to the archive `base`, with a
/// timeline whose items are `items`, the further type rows `extra_types`
/// (class tags from `264`), and the records `records` after the timeline
/// record.
fn timeline_design_on(
    base: Vec<u8>,
    items: &[u64],
    extra_types: &[(&str, &str, u32, &str, &[u64])],
    records: &[(u64, Vec<u8>)],
) -> Vec<u8> {
    const PLACEMENT: &str = "CE2913AA-CFE0-4F04-9102-24424ED3BCFA";
    const POSITION: &str = "8EE00B00-76BB-49AB-8C25-E837FEC5BDA5";
    const LOCATOR: &str = "2E3AC990-483D-4A55-8662-C064B976A957";
    const PATH: &str = "96CBEA21-17E0-4BCB-BA77-04EA87B47934";
    const TIMELINE: &str = "2F4C1849-1A5A-4F6C-A086-8DD445CBF94B";
    const TIMELINE_BASE: &str = "98542EB9-A4F2-4137-A808-DBB5B3CD6159";
    const OTHER: &str = "00000000-0000-4000-8000-000000000002";
    let matrix = [
        [1.0, 0.0, 0.0, 2.0],
        [0.0, 1.0, 0.0, -3.0],
        [0.0, 0.0, 1.0, 4.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    let (mut bulk, _, mut types) = crate::test_support::position::fixture(&[Some(matrix), None]);
    let locator_at = bulk.len();
    crate::test_support::position::append_locator_path(
        &mut bulk,
        &mut types,
        500,
        &["66666666-7777-8888-9999-aaaaaaaaaaaa"],
        &[],
    );
    let placement_at = bulk.len();
    let role = crate::test_support::assembly_fixture::XREF_ROLE;
    let mut placement =
        crate::test_support::legacy_attributed_external_placement(role, false, None);
    placement[4..7].copy_from_slice(b"256");
    bulk.extend(placement);
    let timeline_at = bulk.len();
    lp_ascii(&mut bulk, "263");
    bulk.extend_from_slice(&35_u64.to_le_bytes());
    lp_ascii(&mut bulk, "Timeline");
    bulk.extend_from_slice(&[0, 0]);
    push_reference_u64(&mut bulk, 500);
    bulk.extend_from_slice(&u32::try_from(items.len()).unwrap().to_le_bytes());
    for item in items {
        push_reference_u64(&mut bulk, *item);
    }
    let mut index = vec![
        (500, 0),
        (700, u64::try_from(locator_at).unwrap()),
        (10, u64::try_from(placement_at).unwrap()),
        (35, u64::try_from(timeline_at).unwrap()),
    ];
    for (record, bytes) in records {
        index.push((*record, u64::try_from(bulk.len()).unwrap()));
        bulk.extend_from_slice(bytes);
    }
    let mut rows: Vec<(&str, &str, u32, &str, &[u64])> = vec![
        (PLACEMENT, "", 2, "Component", &[10]),
        (POSITION, "", 6, "Fusion", &[500]),
        (OTHER, "", 0, "Fusion", &[]),
        (LOCATOR, "", 5, "Fusion", &[700]),
        (PATH, "", 1, "Fusion", &[701]),
        (OTHER, "", 0, "Fusion", &[702]),
        (OTHER, "", 0, "Fusion", &[703]),
        (TIMELINE, TIMELINE_BASE, 2, "Fusion", &[35]),
    ];
    rows.extend_from_slice(extra_types);
    let meta = crate::test_support::streams_fixture::design_metastream_with_records(&rows, &index);
    let mut source = zip::ZipArchive::new(Cursor::new(base)).unwrap();
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let stored = cadmpeg_container::member_options(zip::CompressionMethod::Stored);
    for index in 0..source.len() {
        let mut entry = source.by_index(index).unwrap();
        let name = entry.name().unwrap().into_owned();
        let mut bytes = Vec::new();
        Read::read_to_end(&mut entry, &mut bytes).unwrap();
        zip.start_file(name, stored).unwrap();
        zip.write_all(&bytes).unwrap();
    }
    for (name, bytes) in [("BulkStream.dat", bulk), ("MetaStream.dat", meta)] {
        zip.start_file(format!("FusionAssetName[Active]/Design1/{name}"), stored)
            .unwrap();
        zip.write_all(&bytes).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

#[test]
fn geometry_depth_keeps_the_model_without_projecting_the_design_timeline() {
    use cadmpeg_core::decode::DecodeDepth;
    use cadmpeg_ir::DecodeOptions;

    let mut zip = zip::ZipWriter::new_append(Cursor::new(position_design())).unwrap();
    zip.start_file(
        "FusionAssetName[Active]/Breps.BlobParts/Body1.smbh",
        cadmpeg_container::member_options(zip::CompressionMethod::Stored),
    )
    .unwrap();
    zip.write_all(&crate::test_support::smbh_geometry_fixture::synthetic_geometry_smbh())
        .unwrap();
    let bytes = zip.finish().unwrap().into_inner();
    let full = super::decode(bytes.clone());
    let geometry = crate::test_support::archive_session::decode(
        &mut Cursor::new(bytes),
        &DecodeOptions {
            demand: DecodeDepth::Geometry.into(),
            ..DecodeOptions::default()
        },
    )
    .expect("geometry decode with a saved design timeline");

    assert_eq!(geometry.report().depth(), DecodeDepth::Geometry);
    assert_eq!(geometry.ir().scope().depth(), DecodeDepth::Geometry);
    assert!(geometry.ir().design.containers.is_empty());
    assert_eq!(full.ir().design.containers.len(), 1);
    assert!(!geometry.ir().geometry.bodies.is_empty());
    assert_eq!(geometry.ir().geometry, full.ir().geometry);
    assert_eq!(geometry.ir().model.occurrences, full.ir().model.occurrences);
}

#[test]
fn a_timeline_is_one_ordered_container_of_the_root_scope() {
    let decoded = super::decode(position_design());
    let ir = decoded.ir();
    let [scope] = ir.design.scopes.as_slice() else {
        panic!("one design scope: {:#?}", ir.design.scopes)
    };
    assert_eq!(scope.definition, crate::tree::file_root_id());
    let [container] = ir.design.containers.as_slice() else {
        panic!("one container")
    };
    assert_eq!(scope.roots, [container.id().clone()]);
    let Container::Ordered {
        kind,
        members,
        rollback,
        ..
    } = container
    else {
        panic!("ordered container")
    };
    assert_eq!(*kind, OrderedKind::Timeline);
    assert_eq!(*rollback, Some(Rollback::End));
    let rollback_losses = decoded
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == crate::loss::F3dLossCode::HistoryRollbackUnread.kind())
        .collect::<Vec<_>>();
    let [loss] = rollback_losses.as_slice() else {
        panic!("one rollback loss: {rollback_losses:#?}")
    };
    assert!(
        loss.message.contains(container.id().as_str()),
        "{}",
        loss.message
    );
    let [feature] = ir.design.features.as_slice() else {
        panic!("one feature")
    };
    assert_eq!(members, &[Member::Feature(feature.id.clone())]);
    let native = crate::test_support::native_fixture::f3d_native(ir);
    let [position] = native.design_parameter_scopes.as_slice() else {
        panic!("one scope")
    };
    assert_eq!(feature.id, crate::record_ids::neutral_feature_id(position));
    assert_eq!(
        feature
            .native_ref
            .as_ref()
            .map(cadmpeg_ir::ids::Identity::as_str),
        Some(position.id.as_str())
    );
    assert!(matches!(
        &feature.definition.operation,
        FeatureOperation::Native { kind, .. }
            if kind.as_str() == "f3d:Position"
    ));
    let report = cadmpeg_ir::validate_neutral(ir).unwrap();
    let design = report
        .findings
        .iter()
        .filter(|finding| finding.check == Check::Design)
        .collect::<Vec<_>>();
    assert!(design.is_empty(), "{design:#?}");
}

/// A version-2 timeline group record of class tag `264`: plain prefix,
/// ordinal, flag, members, two flag bytes, and label.
fn timeline_group(record: u32, ordinal: u32, members: &[u32], label: &str) -> Vec<u8> {
    let mut bytes = Vec::new();
    crate::test_support::indexed_header(&mut bytes, *b"264", record);
    bytes.extend_from_slice(&[0; 10]);
    bytes.extend_from_slice(&ordinal.to_le_bytes());
    bytes.push(0);
    bytes.extend_from_slice(&u32::try_from(members.len()).unwrap().to_le_bytes());
    for member in members {
        crate::test_support::push_marked_reference(&mut bytes, *member);
    }
    bytes.extend_from_slice(&[0, 0]);
    crate::test_support::lp_utf16(&mut bytes, label);
    bytes
}

/// Two timeline group items and a group that no item names share one
/// timeline record (f3d.md §3.1 "A timeline group has type GUID"). The
/// groups are folders over the runs of their members, and no group is a
/// feature.
#[test]
fn timeline_groups_are_folders_and_no_features() {
    const GROUP: &str = "A917FE80-93D6-45AD-B741-93BB1ACA5E61";
    const GROUP_BASE: &str = "CB844AB6-240D-4fc9-9C9F-3679DC896D6F";
    const GROUND: &str = "21E03EC1-0E53-406D-A852-6D088D4D1E95";
    let bytes = timeline_design_on(
        crate::test_support::assembly_fixture::f3d_without_brep(
            "assembly-design",
            "root.f3d",
            &[("part.f3d", crate::test_support::assembly_fixture::XREF_ROLE)],
        ),
        &[800, 500, 801, 900],
        &[
            (GROUP, GROUP_BASE, 2, "Fusion", &[800, 801, 802]),
            (GROUND, "", 0, "Fusion", &[900]),
        ],
        &[
            (800, timeline_group(800, 1, &[500], "Moves")),
            (801, timeline_group(801, 2, &[900], "")),
            (802, timeline_group(802, 1, &[500], "Inner")),
        ],
    );
    let decoded = super::decode(bytes);
    let ir = decoded.ir();
    let [Container::Ordered {
        members, folders, ..
    }] = ir.design.containers.as_slice()
    else {
        panic!("one ordered timeline: {:#?}", ir.design.containers)
    };
    let kinds = members
        .iter()
        .map(|member| {
            let feature = ir
                .design
                .features
                .iter()
                .find(|feature| matches!(member, Member::Feature(id) if *id == feature.id))
                .expect("member feature");
            match &feature.definition.operation {
                FeatureOperation::Native { kind, .. } => kind.as_str().to_owned(),
                other => format!("{other:?}"),
            }
        })
        .collect::<Vec<_>>();
    assert_eq!(kinds, ["f3d:Position", "f3d:Ground"]);
    assert_eq!(members.len(), ir.design.features.len());
    let refs = ir
        .design
        .features
        .iter()
        .filter_map(|feature| feature.native_ref.as_ref())
        .collect::<std::collections::HashSet<_>>();
    assert_eq!(refs.len(), ir.design.features.len());
    let folder = |name: Option<&str>, first, last| cadmpeg_ir::design::container::Folder {
        name: name.map(str::to_owned),
        first,
        last,
    };
    assert_eq!(
        folders,
        &[
            folder(Some("Moves"), 0, 0),
            folder(Some("Inner"), 0, 0),
            folder(None, 1, 1)
        ]
    );
    let count = |code: crate::loss::F3dLossCode| {
        decoded
            .report()
            .losses
            .iter()
            .filter(|loss| loss.code == code.kind())
            .count()
    };
    assert_eq!(
        count(crate::loss::F3dLossCode::HistoryTimelineGroupNestingAssumed),
        1
    );
    assert_eq!(
        count(crate::loss::F3dLossCode::HistoryTimelineGroupUnread),
        0
    );
    let native = crate::test_support::native_fixture::f3d_native(ir);
    assert_eq!(native.design_timeline_groups.len(), 3);
    let report = cadmpeg_ir::validate_neutral(ir).unwrap();
    let design = report
        .findings
        .iter()
        .filter(|finding| finding.check == Check::Design)
        .collect::<Vec<_>>();
    assert!(design.is_empty(), "{design:#?}");
}

/// A group whose members are not all items of its timeline stands for no
/// folder and charges the unread-group loss; its item is still no feature.
#[test]
fn a_group_whose_members_are_no_run_has_no_folder() {
    let bytes = timeline_design_on(
        crate::test_support::assembly_fixture::f3d_without_brep(
            "assembly-design",
            "root.f3d",
            &[("part.f3d", crate::test_support::assembly_fixture::XREF_ROLE)],
        ),
        &[800, 500],
        &[(
            "A917FE80-93D6-45AD-B741-93BB1ACA5E61",
            "CB844AB6-240D-4fc9-9C9F-3679DC896D6F",
            2,
            "Fusion",
            &[800],
        )],
        &[(800, timeline_group(800, 1, &[500, 901], "Moves"))],
    );
    let decoded = super::decode(bytes);
    let ir = decoded.ir();
    let [Container::Ordered {
        members, folders, ..
    }] = ir.design.containers.as_slice()
    else {
        panic!("one ordered timeline")
    };
    assert_eq!(members.len(), 1);
    assert_eq!(ir.design.features.len(), 1);
    assert!(folders.is_empty(), "{folders:?}");
    let unread = crate::loss::F3dLossCode::HistoryTimelineGroupUnread.kind();
    let losses = &decoded.report().losses;
    assert_eq!(losses.iter().filter(|loss| loss.code == unread).count(), 1);
}

#[test]
fn a_geometry_scope_decode_states_no_design_scope() {
    let bytes = position_design_on(super::f3d_with_smbh(&super::synthetic_geometry_smbh()));
    let full = super::decode(bytes.clone());
    assert!(
        !full.ir().design.scopes.is_empty(),
        "the fixture states a design scope at full depth"
    );
    let geometry = super::EditableDecodeResult::from(
        crate::test_support::archive_session::decode(
            &mut Cursor::new(bytes),
            &cadmpeg_ir::codec::DecodeOptions {
                demand: cadmpeg_core::decode::DecodeDepth::Geometry.into(),
                ..cadmpeg_ir::codec::DecodeOptions::default()
            },
        )
        .expect("geometry-scope decode succeeds"),
    );
    assert_eq!(
        geometry.report().depth(),
        cadmpeg_core::decode::DecodeDepth::Geometry
    );
    let ir = geometry.ir();
    assert!(ir.design.scopes.is_empty());
    assert!(ir.design.containers.is_empty());
    assert!(ir.design.features.is_empty());
    assert!(ir.design.parameters.is_empty());
    assert!(ir.design.configurations.is_empty());
}

fn reciprocal_hole_design(
    first: u8,
    second: u8,
    threaded: bool,
    history: Option<(u32, u32)>,
) -> (Vec<u8>, u64) {
    use crate::test_support::manifest_fixture::write_synthetic_manifests;
    use crate::test_support::streams_fixture::design_metastream_with_records;
    use crate::test_support::{indexed_header, lp_utf16, write_marked_reference};

    let mut bulk = Vec::new();
    indexed_header(&mut bulk, *b"256", 12);
    bulk.extend_from_slice(&[0; 10]);
    bulk.extend_from_slice(&2u32.to_le_bytes());
    push_reference_u64(&mut bulk, 55);
    push_reference_u64(&mut bulk, 56);
    bulk.extend_from_slice(
        &history
            .map_or(u32::MAX, |(current, _)| current)
            .to_le_bytes(),
    );
    lp_utf16(&mut bulk, "Hole");
    let tail_at = cadmpeg_core::decode::u64_from_index(bulk.len());
    // The Thread member adds one marked reference and moves every later field by 11.
    let shift = if threaded { 11 } else { 0 };
    let mut tail = vec![0u8; 98 + shift];
    tail[..4].copy_from_slice(&1u32.to_le_bytes());
    tail[12..16].copy_from_slice(&(1 + u32::from(threaded)).to_le_bytes());
    tail[28 + shift] = first;
    tail[42 + shift..46 + shift].copy_from_slice(
        &history
            .map_or(u32::MAX, |(_, previous)| previous)
            .to_le_bytes(),
    );
    tail[73 + shift] = second;
    let mut references = vec![
        (16, 12),
        (30 + shift, 99),
        (62 + shift, 98),
        (75 + shift, 97),
    ];
    references.push((86 + shift, 12));
    if threaded {
        references.push((27, 100));
    }
    for (offset, record) in references {
        write_marked_reference(&mut tail, offset, record);
    }
    bulk.extend_from_slice(&tail);
    indexed_header(&mut bulk, *b"260", 12);
    let timeline_at = cadmpeg_core::decode::u64_from_index(bulk.len());
    lp_ascii(&mut bulk, "257");
    bulk.extend_from_slice(&35_u64.to_le_bytes());
    lp_ascii(&mut bulk, "Timeline");
    bulk.extend_from_slice(&[0, 0]);
    push_reference_u64(&mut bulk, 12);
    bulk.extend_from_slice(&1u32.to_le_bytes());
    push_reference_u64(&mut bulk, 12);
    let meta = design_metastream_with_records(
        &[
            (
                "1C037A07-4A15-43F6-ABFC-BBF61B9038D4",
                "2EDC2536-D95B-4469-8ACA-DC07124D9C43",
                5,
                "Fusion",
                &[12],
            ),
            (
                "2F4C1849-1A5A-4F6C-A086-8DD445CBF94B",
                "98542EB9-A4F2-4137-A808-DBB5B3CD6159",
                2,
                "Fusion",
                &[35],
            ),
        ],
        &[(12, 0), (35, timeline_at)],
    );
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let stored = cadmpeg_container::member_options(zip::CompressionMethod::Stored);
    write_synthetic_manifests(&mut zip, stored);
    for (name, bytes) in [("BulkStream.dat", bulk), ("MetaStream.dat", meta)] {
        zip.start_file(format!("FusionAssetName[Active]/Design1/{name}"), stored)
            .unwrap();
        zip.write_all(&bytes).unwrap();
    }
    (zip.finish().unwrap().into_inner(), tail_at)
}

/// The suppression flags of a reciprocal Hole tail decide its suppression and
/// a conflict loss names two different flags, whether the current and
/// preceding history-state identities are null, present, or one of each.
#[test]
fn reciprocal_hole_suppression_reaches_the_projected_feature() {
    use cadmpeg_ir::design::dimension::Dimension;

    use crate::loss::F3dLossCode;

    for history in [None, Some((9, 8)), Some((9, u32::MAX)), Some((u32::MAX, 8))] {
        for (first, second, threaded, suppressed, conflict) in [
            (0, 0, false, false, false),
            (1, 1, false, true, false),
            (1, 0, false, true, true),
            (0, 1, false, true, true),
            (0, 0, true, false, false),
            (1, 1, true, true, false),
            (1, 0, true, true, true),
            (0, 1, true, false, false),
        ] {
            let case = format!("flags {first}, {second}, threaded {threaded}, history {history:?}");
            let (archive, tail_at) = reciprocal_hole_design(first, second, threaded, history);
            let decoded = super::decode(archive);
            let [hole] = decoded.ir().design.features.as_slice() else {
                panic!("one Hole feature: {case}");
            };
            assert_eq!(
                hole.suppressed,
                Some(Dimension::Literal(suppressed)),
                "{case}"
            );

            let losses = &decoded.report().losses;
            assert!(
                losses
                    .iter()
                    .any(|loss| loss.code == F3dLossCode::HistoryRollbackUnread.kind()),
                "{case}"
            );
            let conflicts = losses
                .iter()
                .filter(|loss| loss.code == F3dLossCode::FeatureHoleSuppressionConflict.kind())
                .collect::<Vec<_>>();
            if conflict {
                let shift: u64 = if threaded { 11 } else { 0 };
                let [loss] = conflicts.as_slice() else {
                    panic!("one suppression conflict: {case}");
                };
                assert!(
                    loss.message.contains(
                        hole.native_ref
                            .as_ref()
                            .map(cadmpeg_ir::ids::Identity::as_str)
                            .unwrap()
                    ),
                    "{case}"
                );
                assert!(
                    loss.message.contains(&format!(
                        "{first} at byte {} and {second} at byte {}",
                        tail_at + 28 + shift,
                        tail_at + 73 + shift,
                    )),
                    "{case}"
                );
            } else {
                assert!(conflicts.is_empty(), "{case}");
            }

            // The design holds no scope for Thread record 100, so its stored
            // flag has no Thread feature to reach.
            let unbound = losses
                .iter()
                .filter(|loss| loss.code == F3dLossCode::FeatureThreadSuppressionUnbound.kind())
                .collect::<Vec<_>>();
            if threaded {
                let [loss] = unbound.as_slice() else {
                    panic!("one unbound Thread flag: {case}");
                };
                assert!(
                    loss.message.contains(&format!(
                        "Thread suppression flag {second} at byte {} for record 100",
                        tail_at + 73 + 11,
                    )),
                    "{case}"
                );
            } else {
                assert!(unbound.is_empty(), "{case}");
            }
        }
    }
}
