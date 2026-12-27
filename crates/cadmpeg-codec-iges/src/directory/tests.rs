// SPDX-License-Identifier: Apache-2.0

use crate::directory::UseFlag;
use crate::test_support::{assert_lossless, code_count, decode, source_tag};

use crate::global::GlobalTable;
use crate::loss::IgesLossCode;
use crate::test_support::test_curves_and_surfaces::{direction_file, point_file};
use crate::test_support::test_owned::{owned_test_file, OwnedTestEntity};

use super::status;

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
fn blank_directory_status_defaults_to_zero_fields() {
    let result = decode(owned_test_file(&[OwnedTestEntity::new(
        116,
        0,
        "BLANK",
        "        ",
        "116,1,2,3,0;",
    )]));

    assert_eq!(result.ir().geometry.points.len(), 1);
    assert_lossless(&result);
    let validation =
        cadmpeg_check::validate::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(validation.is_ok(), "{validation:#?}");
}

#[test]
fn decode_treats_subordinate_switch_three_as_physically_dependent() {
    let result = decode(direction_file());

    assert!(!result.report().geometry_transferred());
    assert_eq!(result.report().losses.len(), 1);
    let loss = &result.report().losses[0];
    assert_eq!(loss.code, IgesLossCode::EntityRetainedUnprojected.kind());
    assert_eq!(source_tag(loss), Some("directory_entry:D1"));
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
    let validation =
        cadmpeg_check::validate::validate_neutral(result.ir()).expect("validate the neutral model");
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
    use cadmpeg_ir::codec::{Codec, DecodeOptions};
    use std::io::Cursor;

    let source = point_file();
    let expected = crate::IgesCodec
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
        let decoded = crate::IgesCodec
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
        assert!(cadmpeg_check::validate::validate_neutral(decoded.ir())
            .unwrap()
            .is_ok());
    }
}

#[test]
fn late_directory_status_padding_preserves_required_use_codes_with_a_loss() {
    let bytes = owned_test_file(&[OwnedTestEntity::new(
        116,
        0,
        "POINT",
        "       0",
        "116,1,2,3,0;",
    )]);
    let result = decode(bytes);
    assert_eq!(result.ir().geometry.points.len(), 1);
    assert!(code_count(result.report(), IgesLossCode::DirectoryMetadataNoncanonical) > 0);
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
        entities.push(OwnedTestEntity::new(
            116,
            0,
            format!("P{i}"),
            "00010000",
            "116,1,2,3,0;",
        ));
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
