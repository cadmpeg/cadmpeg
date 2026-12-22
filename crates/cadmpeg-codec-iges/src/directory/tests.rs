// SPDX-License-Identifier: Apache-2.0

use crate::directory::{Hierarchy, Subordinate, UseFlag};
use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};

use crate::global::GlobalTable;
use crate::loss::IgesLossCode;
use crate::test_support::test_curves_and_surfaces::{direction_file, point_file};
use crate::test_support::test_owned::{owned_test_file, OwnedTestEntity};
use crate::IgesCodec;

use super::{status, SourceStatus};

#[test]
fn directory_entity_refuses_entity_limit_before_storage() {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, ResourceDimension};

    let bytes = point_file();
    let scan = crate::card::scan(&bytes).unwrap();
    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::service();
    policy.limits.max_entities = 0;
    let (ctx, _) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
    let result = super::parse(&scan, GlobalTable::V5Later, &ctx);
    assert!(matches!(
        result,
        Err(cadmpeg_core::CodecError::ResourceLimit(limit))
            if limit.dimension == ResourceDimension::Entities
                && limit.used == 0
                && limit.additional == 1
    ));

    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service()).unwrap();
    assert!(super::parse(&scan, GlobalTable::V5Later, &ctx).is_ok());
}

#[test]
fn subordinate_switch_dependency_bits_follow_the_four_defined_values() {
    for (subordinate, physical, logical) in [
        (0, false, false),
        (1, true, false),
        (2, false, true),
        (3, true, true),
    ] {
        let status = SourceStatus::from_codes([0, subordinate, 0, 0]);
        assert_eq!(status.is_physically_dependent(), physical);
        assert_eq!(status.is_logically_dependent(), logical);
    }
}

#[test]
fn entity_use_flag_range_follows_the_declared_dialect() {
    for (global_table, use_flag, expected) in [
        (GlobalTable::V4_0, 5, true),
        (GlobalTable::V4_0, 6, false),
        (GlobalTable::V5_0, 6, true),
        (GlobalTable::V5_0, 7, false),
    ] {
        let status = SourceStatus::from_codes([0, 0, use_flag, 0]);
        assert_eq!(status.use_flag(global_table).is_some(), expected);
    }
}

#[test]
fn early_dialects_left_pad_right_justified_status_numbers() {
    for global_table in [GlobalTable::Legacy, GlobalTable::V4_0, GlobalTable::V5_0] {
        let status = status(*b"     201").unwrap();
        assert!(status.is_visible());
        assert_eq!(status.subordinate(), Some(Subordinate::Independent));
        assert_eq!(status.use_flag(global_table), Some(UseFlag::Definition));
        assert_eq!(status.hierarchy(), Some(Hierarchy::GlobalDefer));
    }

    assert!(status(*b"     201").is_ok());
}

#[test]
fn blank_directory_status_defaults_to_zero_fields() {
    let result = IgesCodec
        .decode(
            &mut Cursor::new(owned_test_file(&[OwnedTestEntity {
                entity_type: 116,
                form: 0,
                label: "BLANK".into(),
                status: "        ",
                parameters: "116,1,2,3,0;".into(),
            }])),
            &DecodeOptions::default(),
        )
        .unwrap();

    assert_eq!(result.ir().geometry.points.len(), 1);
    assert!(
        result.report().losses.is_empty(),
        "{:#?}",
        result.report().losses
    );
    let validation = cadmpeg_ir::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(validation.is_ok(), "{validation:#?}");
}

#[test]
fn eight_digit_directory_status_supplies_four_two_digit_fields() {
    let result = IgesCodec
        .decode(
            &mut Cursor::new(owned_test_file(&[OwnedTestEntity {
                entity_type: 116,
                form: 0,
                label: "STATUS".into(),
                status: "01020304",
                parameters: "116,1,2,3,0;".into(),
            }])),
            &DecodeOptions::default(),
        )
        .unwrap();
    let entity = &result.ir().native.namespace_any("iges").unwrap().arenas()["entities"][0];

    assert_eq!(entity.fields().unwrap()["blank_status"], 1);
    assert_eq!(entity.fields().unwrap()["subordinate_status"], 2);
    assert_eq!(entity.fields().unwrap()["use_flag"], 3);
    assert_eq!(entity.fields().unwrap()["hierarchy_status"], 4);
}

#[test]
fn a_nonblank_space_in_the_status_number_quarantines_the_record() {
    for status in ["0000 201", "0000020 "] {
        let result = IgesCodec
            .decode(
                &mut Cursor::new(owned_test_file(&[OwnedTestEntity {
                    entity_type: 116,
                    form: 0,
                    label: "STATUS".into(),
                    status,
                    parameters: "116,1,2,3,0;".into(),
                }])),
                &DecodeOptions::default(),
            )
            .unwrap();

        let native = result.ir().native.namespace_any("iges").unwrap();
        let losses = &result.report().losses;
        assert!(native.arenas()["entities"].is_empty(), "{status}");
        assert_eq!(
            crate::test_support::given_up_part_bytes(&result, ("directory-entry", 1)).len(),
            161,
            "{status}"
        );
        assert_eq!(losses.len(), 1, "{status}: {losses:#?}");
        assert_eq!(
            losses[0].code,
            cadmpeg_ir::unknown::part::record_unreadable_kind()
        );
        assert!(losses[0]
            .message
            .contains("the status number is neither blank"));
        crate::test_support::assert_given_up(&losses[0], ("directory-entry", 1));
    }
}

#[test]
fn inspect_reports_directory_entity_and_form_census() {
    let bytes = point_file();

    let summary = IgesCodec
        .inspect(
            &mut Cursor::new(bytes),
            &cadmpeg_core::decode::InspectOptions::default(),
        )
        .unwrap();

    assert!(summary.notes.contains(&"entities=1".into()));
    assert!(summary.notes.contains(&"entity.116.form.0=1".into()));
    assert!(summary.notes.contains(&"parameter_records=1".into()));
    assert!(summary.notes.contains(&"parameter_tokens=4".into()));
}

#[test]
fn decode_treats_subordinate_switch_three_as_physically_dependent() {
    let result = IgesCodec
        .decode(
            &mut Cursor::new(direction_file()),
            &DecodeOptions::default(),
        )
        .unwrap();

    assert!(!result.report().geometry_transferred());
    assert_eq!(result.report().losses.len(), 1);
    let loss = &result.report().losses[0];
    assert_eq!(loss.code, IgesLossCode::EntityRetainedUnprojected.kind());
    assert_eq!(
        loss.provenance
            .as_ref()
            .and_then(|provenance| provenance.tag.as_deref()),
        Some("directory_entry:D1")
    );
    let native = result.ir().native.namespace_any("iges").unwrap();
    assert_eq!(native.arenas()["directions"].len(), 1);
    let direction_fields = native.arenas()["directions"][0].fields().unwrap();
    let components = direction_fields["components"].as_array().unwrap();
    assert_eq!(components[0], 2.0);
    assert_eq!(components[1], -3.0);
    assert_eq!(components[2], 4.0);
    assert_eq!(
        native.arenas()["directions"][0].fields().unwrap()["physically_dependent"],
        true
    );
    let validation = cadmpeg_ir::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(validation.is_ok(), "{:#?}", validation.findings);
}

#[test]
fn residual_status_fields_preserve_numeric_wire_values() {
    for global_table in [GlobalTable::V4_0, GlobalTable::V5Later] {
        let parsed = status(*b"99999999").unwrap();
        assert!(parsed.use_flag(global_table).is_none());
        assert!(!parsed.is_physically_dependent());
        assert!(!parsed.is_logically_dependent());
        assert_eq!(parsed.codes(), [99, 99, 99, 99]);
    }
    let early = status(*b"00000600").unwrap();
    let later = status(*b"00000600").unwrap();
    assert_eq!(early, later);
    assert!(early.use_flag(GlobalTable::V4_0).is_none());
    assert_eq!(
        later.use_flag(GlobalTable::V5Later),
        Some(UseFlag::Construction)
    );
    assert_eq!(early.codes(), later.codes());
}

#[test]
fn unreadable_directory_metadata_preserves_independent_point_geometry() {
    let source = point_file();
    let expected = IgesCodec
        .decode(&mut Cursor::new(&source), &DecodeOptions::default())
        .unwrap();
    for (card_index, column, field) in [
        (0, 3, "line_font"),
        (0, 4, "level"),
        (0, 5, "view"),
        (0, 7, "label_display"),
        (1, 1, "line_weight"),
        (1, 2, "color"),
        (1, 8, "subscript"),
    ] {
        let mut changed = source.clone();
        let starts = changed
            .split_inclusive(|byte| *byte == b'\n')
            .scan(0, |offset, line| {
                let start = *offset;
                *offset += line.len();
                Some((start, line))
            })
            .filter(|(_, line)| line.get(72) == Some(&b'D'))
            .map(|(offset, _)| offset)
            .collect::<Vec<_>>();
        let start = starts[card_index] + 8 * column;
        changed[start..start + 8].copy_from_slice(b"     BAD");
        let decoded = IgesCodec
            .decode(&mut Cursor::new(&changed), &DecodeOptions::default())
            .unwrap();
        assert_eq!(
            decoded
                .ir()
                .geometry
                .points
                .iter()
                .map(|point| (&point.id, point.position()))
                .collect::<Vec<_>>(),
            expected
                .ir()
                .geometry
                .points
                .iter()
                .map(|point| (&point.id, point.position()))
                .collect::<Vec<_>>(),
            "{field}"
        );
        assert_eq!(
            decoded.ir().geometry.bodies,
            expected.ir().geometry.bodies,
            "{field}"
        );
        assert_eq!(
            decoded.ir().native.namespace_any("iges").unwrap().arenas()["entities"][0]
                .fields()
                .unwrap()[field],
            serde_json::Value::Null,
            "{field}"
        );
        assert!(decoded
            .report()
            .losses
            .iter()
            .any(|loss| loss.code == IgesLossCode::DirectoryMetadataUnreadable.kind()));
        assert!(cadmpeg_ir::validate_neutral(decoded.ir()).unwrap().is_ok());
    }
}

#[test]
fn late_directory_status_padding_preserves_required_use_codes_with_a_loss() {
    let bytes = owned_test_file(&[OwnedTestEntity {
        entity_type: 116,
        form: 0,
        label: "POINT".into(),
        status: "       0",
        parameters: "116,1,2,3,0;".into(),
    }]);
    let result = IgesCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap();
    assert_eq!(result.ir().geometry.points.len(), 1);
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == IgesLossCode::DirectoryMetadataNoncanonical.kind()));
}

#[test]
fn directory_summary_counts_entities_by_type_and_form() {
    let entries = [crate::test_support::directory_target(1, 116)];
    assert_eq!(
        super::summary_notes(&entries),
        ["entities=1", "entity.116.form.0=1"]
    );
}

#[test]
fn seq_index_matches_btree_on_sparse_and_non_odd_sequences() {
    let pairs: Vec<(u32, i64)> = vec![
        (1, 10),
        (3, 30),
        (5, 50),
        (3, 31),
        (2, 20),
        (4, 40),
        (0, -1),
        (9_999_999, 999),
        (7, 70),
    ];
    let reference: std::collections::BTreeMap<u32, i64> = pairs.iter().copied().collect();
    let index = super::SeqIndex::from_pairs(pairs.len(), pairs);
    for seq in [0, 1, 2, 3, 4, 5, 6, 7, 9, 11, 1001, 9_999_997, 9_999_999] {
        assert_eq!(index.get(seq), reference.get(&seq), "seq={seq}");
    }
}

#[test]
fn directory_parse_parallel_and_fast_int_match_serial() {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, ResourceDimension};

    fn legacy_int(field: [u8; 8], name: &'static str) -> Result<i64, super::DirectoryDefect> {
        let text = std::str::from_utf8(&field)
            .map_err(|_| super::DirectoryDefect::FieldNotAscii(name))?
            .trim();
        if text.is_empty() {
            return Ok(0);
        }
        text.parse::<i64>()
            .map_err(|_| super::DirectoryDefect::FieldNotAnInteger(name))
    }

    let fields: [[u8; 8]; 13] = [
        *b"        ",
        *b"     116",
        *b"    -124",
        *b"+42     ",
        *b"\t\n  7\r\x0b\x0c",
        *b"  -00001",
        *b"99999999",
        *b"    1 2 ",
        *b"       +",
        *b"   12.3 ",
        *b"bad     ",
        [b' ', b' ', 0xc3, 0xa9, b' ', b' ', b' ', b' '],
        [b' ', 0xff, b'1', b' ', b' ', b' ', b' ', b' '],
    ];
    for field in fields {
        assert_eq!(
            super::integer(field, "test"),
            legacy_int(field, "test"),
            "field={field:?}"
        );
    }

    let mut entities = Vec::with_capacity(2200);
    for i in 0..2200 {
        entities.push(OwnedTestEntity {
            entity_type: 116,
            form: 0,
            label: format!("P{i}"),
            status: "00010000",
            parameters: "116,1,2,3,0;".into(),
        });
    }
    let bytes = owned_test_file(&entities);
    let scan = crate::card::scan(&bytes).unwrap();
    let lines: Vec<_> = scan.section(crate::card::Section::Directory).collect();
    let mut serial_entries = Vec::new();
    let mut serial_quarantined = Vec::new();
    for pair in lines.chunks_exact(2) {
        match super::parse_pair(pair[0].0, pair[0].1, pair[1].1, GlobalTable::V5Later) {
            Ok(entry) => serial_entries.push(entry),
            Err(defect) => serial_quarantined.push(super::quarantine(pair[0], &pair[1..], defect)),
        }
    }

    let (parsed_entries, parsed_quarantined) =
        crate::test_support::with_service_context(&bytes, |ctx| {
            super::parse(&scan, GlobalTable::V5Later, ctx)
        })
        .unwrap();
    assert_eq!(parsed_entries, serial_entries);
    assert_eq!(parsed_quarantined, serial_quarantined);
    assert_eq!(parsed_entries.len(), 2200);

    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::service();
    policy.limits.max_entities = 1500;
    let (ctx, _) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
    let err = super::parse(&scan, GlobalTable::V5Later, &ctx).unwrap_err();
    assert!(
        matches!(
            err,
            cadmpeg_core::CodecError::ResourceLimit(limit)
                if limit.dimension == ResourceDimension::Entities
                    && limit.used == 1500
                    && limit.additional == 1
        ),
        "{err:?}"
    );
}
