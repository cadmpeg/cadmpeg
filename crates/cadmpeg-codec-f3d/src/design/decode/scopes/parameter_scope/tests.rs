// SPDX-License-Identifier: Apache-2.0

use super::{reference_table_ends_at, unread_records_loss};
use crate::loss::F3dLossCode;
use crate::test_support::{indexed_header, lp_utf16};
use std::collections::BTreeSet;

fn marked_named_scope(
    kind: &str,
    label: &str,
    associated: &[u32],
    middle: Option<u32>,
    closing: Option<u32>,
) -> Vec<u8> {
    use crate::test_support::push_reference_u64;
    let mut bytes = Vec::new();
    indexed_header(&mut bytes, *b"300", 100);
    bytes.resize(100, 0);
    bytes.extend_from_slice(&4u32.to_le_bytes());
    for member in [110, 111, 120, 121] {
        push_reference_u64(&mut bytes, member);
    }
    bytes.extend_from_slice(&u32::MAX.to_le_bytes());
    lp_utf16(&mut bytes, kind);
    bytes.extend_from_slice(&1u32.to_le_bytes());
    bytes.extend_from_slice(&0u32.to_le_bytes());
    lp_utf16(&mut bytes, label);
    bytes.extend_from_slice(&u32::try_from(associated.len()).unwrap().to_le_bytes());
    for &member in associated {
        push_reference_u64(&mut bytes, u64::from(member));
    }
    bytes.extend_from_slice(&[0; 3]);
    push_reference_u64(&mut bytes, 602);
    if let Some(member) = middle {
        push_reference_u64(&mut bytes, u64::from(member));
    } else {
        bytes.push(0);
    }
    bytes.extend_from_slice(&4u32.to_le_bytes());
    bytes.extend_from_slice(&257u32.to_le_bytes());
    bytes.extend_from_slice(&1.25f64.to_le_bytes());
    bytes.extend_from_slice(&257u32.to_le_bytes());
    push_reference_u64(&mut bytes, 601);
    bytes.extend_from_slice(&[1, 0, 0]);
    push_reference_u64(&mut bytes, 600);
    if let Some(member) = closing {
        push_reference_u64(&mut bytes, u64::from(member));
    } else {
        bytes.push(0);
    }
    bytes.push(0);
    indexed_header(&mut bytes, *b"260", 100);
    bytes
}
#[test]
fn a_scanned_count_whose_table_overflows_is_rejected_not_fatal() {
    assert!(reference_table_ends_at(100, 2, 11, 126));
    assert!(!reference_table_ends_at(100, 3, 11, 126));
    assert!(!reference_table_ends_at(100, 0, 11, 104));
    assert!(!reference_table_ends_at(100, usize::MAX, 11, 126));
    assert!(!reference_table_ends_at(usize::MAX - 2, 1, 11, 126));
    let wide = usize::MAX / 11 + 1;
    assert!(!reference_table_ends_at(100, wide, 11, 126));
}
#[test]
fn a_malformed_rectangular_pattern_is_a_local_loss() {
    let mut losses = Vec::new();
    let construction = super::rectangular_construction_or_native(
        Err(cadmpeg_core::CodecError::malformed(
            "direction records must use the same distance representation",
        )),
        "f3d:scope#10",
        &mut losses,
    )
    .unwrap();
    assert!(construction.is_none());
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        crate::loss::F3dLossCode::FeatureRectangularPatternConstructionNative.kind()
    );
    assert!(
        super::rectangular_construction_or_native(Ok(None), "f3d:scope#11", &mut losses).is_ok()
    );
    assert_eq!(losses.len(), 1);
}
#[test]
fn rectangular_pattern_recovery_preserves_file_level_errors() {
    let mut losses = Vec::new();
    let error = super::rectangular_construction_or_native(
        Err(cadmpeg_core::CodecError::WrongFormat("source".into())),
        "f3d:scope#10",
        &mut losses,
    )
    .unwrap_err();
    assert!(matches!(error, cadmpeg_core::CodecError::WrongFormat(reason) if reason == "source"));
    assert!(losses.is_empty());
}
#[test]
fn parameter_scope_chunked_parallel_matches_single_stream_parse() {
    use crate::test_support::manifest_fixture::write_synthetic_manifests;
    use crate::test_support::zip_fixture::with_scan;
    use std::io::{Cursor, Write};
    let mut bytes = Vec::new();
    for index in 0..72u32 {
        let mut frame =
            marked_named_scope("Combine", &format!("Combine{index:02}"), &[], None, None);
        let rec = (100 + index).to_le_bytes();
        frame[7..11].copy_from_slice(&rec);
        let tail = frame.len() - 4;
        frame[tail..].copy_from_slice(&rec);
        bytes.extend_from_slice(&frame);
    }
    let stored = cadmpeg_container::member_options(zip::CompressionMethod::Stored);
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    write_synthetic_manifests(&mut zip, stored);
    zip.start_file("FusionAssetName[Active]/Design1/BulkStream.dat", stored)
        .unwrap();
    zip.write_all(&bytes).unwrap();
    let archive = zip.finish().unwrap().into_inner();
    with_scan(&archive, |scan| {
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        let sources = super::ParameterScopeSources::default();
        let parallel = super::decode_parameter_scopes_with_mode(
            &ctx,
            scan,
            &sources,
            super::PrereqMode::FullDesign,
        )
        .unwrap();
        let entry = scan
            .entries
            .iter()
            .find(|entry| entry.name == "FusionAssetName[Active]/Design1/BulkStream.dat")
            .unwrap();
        let mut serial = super::read_streams(
            &ctx,
            scan,
            &sources,
            super::PrereqMode::FullDesign,
            &[entry],
        )
        .unwrap()
        .decoded;
        serial.scopes.sort_by(|a, b| a.id.cmp(&b.id));
        assert_eq!(parallel.scopes.len(), 72);
        assert_eq!(parallel.scopes, serial.scopes);
        assert_eq!(parallel.losses, serial.losses);
    });
}

/// A Position of the first stream has a joined path, and one of the second
/// stream a path that each scope can have.
#[test]
fn a_joined_position_path_takes_no_budget_of_a_scope_in_a_later_stream() {
    use crate::test_support::manifest_fixture::write_synthetic_manifests;
    use crate::test_support::position::{append_identity_locator_paths, fixture, OCCURRENCE_KEY};
    use crate::test_support::zip_fixture::with_scan;
    use std::io::{Cursor, Write};
    let keys = [OCCURRENCE_KEY; 32];
    let streams: [(&str, &[&[&str]]); 2] = [
        ("Design1", &[&keys, &keys]),
        ("FusionDesignSegmentType2", &[&keys]),
    ];
    let stored = cadmpeg_container::member_options(zip::CompressionMethod::Stored);
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    write_synthetic_manifests(&mut zip, stored);
    let mut rows = Vec::new();
    for (stream, paths) in streams {
        let (mut bytes, _, mut types) = fixture(&[Some([[1.0; 4]; 4])]);
        append_identity_locator_paths(&mut bytes, &mut types, 6, paths);
        zip.start_file(
            format!("FusionAssetName[Active]/{stream}/BulkStream.dat"),
            stored,
        )
        .unwrap();
        zip.write_all(&bytes).unwrap();
        let meta = format!("f3d:FusionAssetName[Active]/{stream}/MetaStream.dat");
        let position = types.get(500_u64).unwrap();
        let entities = [(1, position), (500, position)]
            .into_iter()
            .chain((700..706_u64).filter_map(|entity| Some((entity, types.get(entity)?))));
        for (ordinal, (entity, (guid, version))) in entities.enumerate() {
            let at = u64::try_from(ordinal).unwrap();
            rows.push(crate::design::test_support::segment_type(
                format!("{meta}:design-type#{at}"),
                at,
                guid,
                version,
                vec![entity],
            ));
        }
    }
    let archive = zip.finish().unwrap().into_inner();
    let read = with_scan(&archive, |scan| {
        let sources = super::ParameterScopeSources {
            types: &rows,
            ..Default::default()
        };
        let mut read = Vec::new();
        for limit in (0..256 * 1024).step_by(1024) {
            let mut policy = cadmpeg_core::decode::DecodePolicy::service();
            policy.limits.max_retained_bytes = limit;
            crate::test_support::with_decode_policy(&policy, |ctx| {
                let scopes = super::decode_parameter_scopes(ctx, scan, &sources)
                    .unwrap()
                    .scopes;
                let paths = scopes.iter().map(|scope| {
                    let positions = scope.captured_positions.as_ref()?;
                    Some(positions.rows[0].path_index)
                });
                read.push(paths.collect::<Vec<_>>());
            });
        }
        read.dedup();
        read
    });
    assert_eq!(
        read,
        [
            [None, None],
            [Some(None), None],
            [Some(None), Some(Some(0))],
            [Some(Some(0)), Some(Some(0))]
        ]
    );
}

#[test]
fn a_frame_length_inside_a_payload_does_not_make_two_envelopes_differ() {
    use cadmpeg_f3d_native::records::feature::scope::DesignScopePayloadMut;
    let result = crate::test_support::native_fixture::decode_full(include_bytes!(
        "../../../../../../../corpus/f3d/chamfer_mixed_sets.f3d"
    ));
    let native = crate::test_support::native_fixture::f3d_native(result.ir());
    let stored = native
        .design_parameter_scopes
        .iter()
        .find(|scope| scope.chamfer_sets().is_some())
        .expect("a chamfer with sets");
    let compare =
        |edit: fn(&mut cadmpeg_f3d_native::records::feature::chamfer_set::DesignChamferSet)| {
            let mut other = stored.clone();
            let DesignScopePayloadMut::Chamfer(chamfer) = other.payload_mut() else {
                panic!("a chamfer")
            };
            edit(&mut chamfer.sets.as_mut().unwrap().sets[0]);
            let ctx = cadmpeg_core::decode::test_support::service_decode_context();
            super::compare_scope_variant_payloads(&ctx, stored, &other).unwrap()
        };
    assert!(matches!(
        compare(|set| set.frame_length += 1),
        super::EnvelopeComparison::Equivalent
    ));
    assert!(matches!(
        compare(|set| set.tangent_chain = !set.tangent_chain),
        super::EnvelopeComparison::Different
    ));
}

/// The body group of a Scale can read by the shared readers alone. That does not
/// change which of two envelopes is kept.
#[test]
fn two_scale_envelopes_compare_by_the_layout_beside_a_plain_group() {
    use cadmpeg_f3d_native::records::feature::body_ops::{
        DesignScaleFactors, DesignScaleOperation,
    };
    use cadmpeg_f3d_native::records::feature::scope::{DesignParameterScope, DesignScopePayload};
    let scale = |assumed_layout, assumed_beside_plain_group| {
        let operation = DesignScaleOperation {
            body_group_record_index: 102,
            further_body_group_record_indices: Vec::new(),
            center_record_index: 105,
            center_position: None,
            factors: DesignScaleFactors::Uniform {
                factor: cadmpeg_ir::scalar::PositiveReal::new(2.0).unwrap(),
                offset: 40,
            },
            matrix_offset: None,
            assumed_layout,
            assumed_beside_plain_group,
        };
        let payload = DesignScopePayload::Scale(Some(operation));
        DesignParameterScope::try_empty("stream:scope", payload, 100).unwrap()
    };
    for (left, right, expected) in [
        (
            scale(false, true),
            scale(true, true),
            super::EnvelopeComparison::Equivalent,
        ),
        (
            scale(true, false),
            scale(true, true),
            super::EnvelopeComparison::Different,
        ),
    ] {
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        let compared = super::compare_scope_variant_payloads(&ctx, &left, &right).unwrap();
        assert_eq!(compared, expected);
    }
}

#[test]
fn another_stored_distance_makes_two_extrude_envelopes_differ() {
    use cadmpeg_f3d_native::records::feature::fixed_parameters::{
        DesignFixedExtrudeParameters, DesignFixedExtrudeScalar,
    };
    use cadmpeg_ir::scalar::FiniteReal;
    type Lane = fn(&mut DesignFixedExtrudeParameters) -> &mut Option<DesignFixedExtrudeScalar>;
    let result = crate::test_support::native_fixture::decode_full(include_bytes!(
        "../../../../../../../corpus/f3d/extrude_from_face_bottom_minus5.f3d"
    ));
    let native = crate::test_support::native_fixture::f3d_native(result.ir());
    let stored = native
        .design_parameter_scopes
        .iter()
        .find(|scope| scope.extrude_prologue().is_some())
        .expect("an extrude");
    let with = |lane: Lane, stored_lane: Option<(f64, u64)>| {
        let mut lanes = DesignFixedExtrudeParameters::default();
        *lane(&mut lanes) = stored_lane.map(|(value, value_offset)| DesignFixedExtrudeScalar {
            value: FiniteReal::new(value).unwrap(),
            record_index: 7,
            value_offset,
        });
        let mut scope = stored.clone();
        scope.extrude_mut().unwrap().fixed_extrude_parameters = Some(lanes);
        scope
    };
    let lanes: [(&str, Lane); 3] = [
        ("profile_offset", |lanes| &mut lanes.profile_offset),
        ("side_one_offset", |lanes| &mut lanes.side_one_offset),
        ("side_two_offset", |lanes| &mut lanes.side_two_offset),
    ];
    for (name, lane) in lanes {
        let first = with(lane, Some((0.5, 100)));
        let compare = |other| {
            let ctx = cadmpeg_core::decode::test_support::service_decode_context();
            super::compare_scope_variant_payloads(&ctx, &first, &with(lane, other)).unwrap()
        };
        assert_eq!(
            compare(Some((0.5, 900))),
            super::EnvelopeComparison::Equivalent,
            "{name} at another place"
        );
        for other in [Some((0.75, 100)), None] {
            assert_eq!(
                compare(other),
                super::EnvelopeComparison::Different,
                "{name} {other:?}"
            );
        }
    }
}

#[test]
fn the_loss_of_unread_records_names_each_of_them() {
    let loss = |family, records: &[u32]| {
        let records = records.iter().copied().collect::<BTreeSet<_>>();
        unread_records_loss(family, &records, "BulkStream.dat")
    };
    assert_eq!(
        loss("Extrude", &[42, 40, 41]).map(|loss| loss.message).as_deref(),
        Some("3 Extrude record(s) of BulkStream.dat have no admitted scope frame; their features are not read. Records: 40, 41, 42.")
    );
    assert_eq!(loss("Extrude", &[]).map(|loss| loss.message), None);
    for (family, code) in [
        ("Extrude", F3dLossCode::FeatureScopeEnvelopeUnparsed),
        ("Position", F3dLossCode::PositionEnvelopeUnparsed),
    ] {
        assert_eq!(loss(family, &[40]).map(|loss| loss.code), Some(code.kind()));
    }
}
