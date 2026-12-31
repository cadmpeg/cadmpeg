// SPDX-License-Identifier: Apache-2.0

use super::*;

const STREAM: &str = "FusionAssetName[Active]/Design1/BulkStream.dat";

fn stated(text: &str) -> DesignParameter {
    use cadmpeg_ir::design::expr::{Expression, ExpressionDialect, ExpressionToken};

    let (decoded, _) = crate::integration_tests::configuration_wire::fixture(false);
    let mut parameter = decoded.ir().design.parameters[0].clone();
    parameter.definition =
        cadmpeg_ir::design::parameter::ParameterDefinition::Expression(Expression::Source {
            dialect: ExpressionDialect::Fusion,
            tokens: vec![ExpressionToken::Text(text.into())],
            unplaced: Vec::new(),
        });
    parameter
}

#[test]
fn a_resize_moves_outer_and_nested_index_offsets_after_the_expression() {
    let mut frame = crate::design::test_support::parameter_record(
        None,
        "3 mm",
        "User Parameter",
        Some("mm"),
        "Width",
        0.3,
    );
    let end = u64::try_from(frame.len()).unwrap();
    crate::test_support::indexed_header(&mut frame, *b"257", 19);
    let record = decode_parameter_frame(&frame[..usize::try_from(end).unwrap()], STREAM, 0)
        .unwrap()
        .unwrap();
    let id = neutral_parameter_id(&record);
    let changed = Change {
        parameter: stated("143 mm"),
        expression: true,
        value: false,
    };
    let edit = replacement(
        &frame,
        STREAM,
        &record,
        &id,
        &changed,
        &BTreeMap::new(),
        None,
    )
    .unwrap();
    let nested = record.evaluated_value_offset();
    let mut meta = crate::test_support::streams_fixture::design_metastream_with_records(
        &[],
        &[(71, 0), (19, end)],
    );
    let second_index = meta.len() - 20;
    let mut secondary = Vec::new();
    secondary.extend_from_slice(&1u32.to_le_bytes());
    secondary.extend_from_slice(&71u64.to_le_bytes());
    secondary.extend_from_slice(&nested.to_le_bytes());
    meta.splice(second_index..second_index + 4, secondary);
    let after = crate::metastream::relocate_records(&meta, "MetaStream", frame.len(), |at| {
        relocate(at, std::slice::from_ref(&edit))
    })
    .unwrap();
    let parsed = crate::metastream::parse(&after, "MetaStream").unwrap();
    assert_eq!(parsed.records[0].bulk_offset, 0);
    assert_eq!(parsed.records[1].bulk_offset, end + 4);
    assert_eq!(parsed.secondary_records[0].bulk_offset, nested + 4);
    assert_eq!(
        relocate(record.expression_offset(), std::slice::from_ref(&edit)),
        None
    );
}

#[test]
fn overlapping_parameter_edits_reach_splice_and_fail_loudly() {
    use std::io::Write as _;

    let mut frame = crate::design::test_support::parameter_record(
        None,
        "3 mm",
        "User Parameter",
        Some("mm"),
        "Width",
        0.3,
    );
    let end = u64::try_from(frame.len()).unwrap();
    crate::test_support::indexed_header(&mut frame, *b"257", 19);
    let record_a = decode_parameter_frame(&frame[..usize::try_from(end).unwrap()], STREAM, 0)
        .unwrap()
        .unwrap();
    let mut record_b = record_a.clone();
    record_b.record_index = record_a.record_index + 1;
    let id_a = neutral_parameter_id(&record_a);
    let id_b = neutral_parameter_id(&record_b);
    let change = || Change {
        parameter: stated("143 mm"),
        expression: true,
        value: false,
    };

    let stored = cadmpeg_container::member_options(zip::CompressionMethod::Stored);
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    crate::test_support::manifest_fixture::write_synthetic_manifests(&mut zip, stored);
    zip.start_file(STREAM, stored).unwrap();
    zip.write_all(&frame).unwrap();
    let archive = zip.finish().unwrap().into_inner();
    let policy = cadmpeg_core::decode::DecodePolicy::desktop();
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, root) =
        cadmpeg_core::decode::DecodeContext::from_root_bytes(&archive, &arena, &policy).unwrap();
    let scan = crate::container::scan_with(
        &ctx,
        root,
        crate::container::ScanOptions::new(crate::container::ScanScope::Write, 1),
    )
    .unwrap();

    let native = F3dNative {
        design_parameters: vec![record_a, record_b],
        ..F3dNative::default()
    };
    let mut plan = Parameters {
        changes: BTreeMap::from([(id_a, change()), (id_b, change())]),
        bulk: BTreeMap::new(),
        meta: BTreeMap::new(),
        written: BTreeMap::new(),
    };
    plan.locate(&scan, &native, &Design::default()).unwrap();
    assert!(
        plan.bulk.contains_key(STREAM),
        "locate must not silently drop overlapping parameter edits"
    );
    let error = plan
        .rewrite_bulk(STREAM, &mut frame)
        .expect_err("overlapping edits must fail via splice");
    assert!(error.to_string().contains("overlaps"), "{error}");
}
