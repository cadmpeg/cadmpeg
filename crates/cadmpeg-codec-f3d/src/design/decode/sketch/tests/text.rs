// SPDX-License-Identifier: Apache-2.0
use cadmpeg_core::decode::u64_from_index;
use cadmpeg_core::serde_erase::json;

use crate::design::test_support::push_reference;
use crate::test_support::lp_utf16;
use cadmpeg_ir::math::Point2;

const EPS_TEXT_ROTATION: f64 = 1.0e-12;

#[test]
fn skipped_text_charges_a_loss_and_keeps_its_sibling() {
    use crate::design::test_support::{design_type, primary_record};

    let mut unreadable = sketch_text_record(
        &[("textex_tag", 800)],
        [None, None],
        Some((f64::MAX, 0.0, 0.0)),
    );
    unreadable[4..7].copy_from_slice(b"256");
    unreadable[7..15].copy_from_slice(&41u64.to_le_bytes());
    let mut sibling =
        sketch_text_record(&[("textex_tag", 801)], [None, None], Some((1.0, 2.0, 0.0)));
    sibling[4..7].copy_from_slice(b"256");
    sibling[7..15].copy_from_slice(&42u64.to_le_bytes());
    let sibling_start = unreadable.len();
    unreadable.extend_from_slice(&sibling);
    let meta = crate::metastream::MetaStream {
        types: vec![design_type(
            "E0618268-3A06-450E-9E94-7CF4C2E66802",
            None,
            4,
            "Geometry",
            vec![41, 42],
        )],
        records: vec![primary_record(41, 0), primary_record(42, sibling_start)],
        secondary_records: Vec::new(),
    };
    let mut given_up = Vec::new();
    let texts =
        decode_sketch_texts_from_stream(&unreadable, &meta, "Design/BulkStream.dat", &mut given_up)
            .unwrap();
    assert_eq!(texts.len(), 1);
    assert_eq!(texts[0].record_index, 42);
    assert_eq!(
        texts[0].placement().unwrap().anchor.get(),
        Point2::new(10.0, 20.0)
    );
    let [frame] = given_up.as_slice() else {
        panic!("one given-up text frame: {given_up:?}");
    };
    assert_eq!(frame.span(), ("Design/BulkStream.dat", 0..sibling_start));
}

use crate::design::decode::sketch::decode_sketch_points_from_stream;

use crate::design::decode::sketch::decode_sketch_texts_from_stream;

use crate::design::decode::sketch::decode_sketch_curve_identities_from_stream;

#[test]
fn text_fixture_records_preserve_styles_and_refuse_unrepresented_orientation() {
    let cases = crate::test_support::sketch_text::text_fixture_records();
    for case in cases {
        let text = case.decode();
        assert_eq!(text.text, case.text, "{}", case.label);
        assert_eq!(text.font_family, case.font_family, "{}", case.label);
        assert_eq!(text.font_weight, case.font_weight, "{}", case.label);
        assert_eq!(
            text.height.get().to_bits(),
            (case.height_cm * 10.0).to_bits(),
            "{}",
            case.label
        );
        assert_eq!(text.raw_bytes, case.source_hex, "{}", case.label);
        assert_eq!(
            super::super::sketch_text_neutral_state(&text),
            Some(case.neutral_state),
            "{}",
            case.label
        );
        let replay: crate::records::sketch_geometry::SketchText =
            json::from_value(json::to_value(&text).unwrap()).unwrap();
        assert_eq!(replay, text, "{}", case.label);
    }
}

#[test]
fn txt_tag_font_weight_is_retained_without_a_neutral_weight_assignment() {
    let mut bytes = txt_tag_sketch_text_record(&[("txt_tag", 115)], &[261], &[261], (0.0, 0.0));
    let weight_offsets: Vec<_> = bytes
        .windows(4)
        .enumerate()
        .filter_map(|(offset, value)| (value == 400i32.to_le_bytes()).then_some(offset))
        .collect();
    assert_eq!(weight_offsets.len(), 1);
    let weight_offset = weight_offsets[0];
    for weight in [i32::MIN, -1, 0, 700, 701, 900, i32::MAX] {
        bytes[weight_offset..weight_offset + 4].copy_from_slice(&weight.to_le_bytes());
        let text = super::super::decode_sketch_text_record(
            &bytes,
            "Design/BulkStream.dat",
            "329".to_owned().try_into().unwrap(),
            4,
            304,
            0,
        )
        .unwrap()
        .unwrap();
        assert_eq!(text.font_weight, weight);
        assert_eq!(text.raw_bytes.as_ref(), bytes);
        assert!(!crate::design::sketches::text_admits(&text));
    }
}

#[test]
fn native_sketch_text_refuses_zero_height() {
    let text = decode_sketch_text(&sketch_text_record(
        &[("textex_tag", 109)],
        [None, None],
        None,
    ))
    .expect("sketch text record");
    let mut zero_height = json::to_value(&text).expect("serialize sketch text");
    zero_height["height"] = cadmpeg_core::json!(0.0);
    assert!(json::from_value::<crate::records::sketch_geometry::SketchText>(zero_height).is_err());
}

#[test]
fn native_sketch_text_refuses_negative_width_factor() {
    let text = decode_sketch_text(&sketch_text_record(
        &[("textex_tag", 109)],
        [None, None],
        None,
    ))
    .expect("sketch text record");
    let mut negative_width = json::to_value(&text).expect("serialize sketch text");
    negative_width["width_factor"] = cadmpeg_core::json!(-1.0);
    assert!(
        json::from_value::<crate::records::sketch_geometry::SketchText>(negative_width).is_err()
    );
}

#[test]
fn indexed_textex_tag_sketch_text_record_decodes_frame_and_path_types() {
    for text_type in [0, 1] {
        let bytes = indexed_sketch_text_record(text_type);
        let text = decode_sketch_text_at(&bytes, 3).expect("indexed sketch text record");
        assert_eq!(text.record_index, 304);
        assert_eq!(text.owner_reference, 227);
        assert_eq!(text.entity_genesis, Some(0));
        assert_eq!(text.persistent_id, Some(117));
        assert_eq!(text.text, "B6 Probe 47");
        assert_eq!(text.font_family, "Arial");
        assert_eq!(text.font_weight, 400);
        assert_eq!(text.height.get(), 6.0);
        assert_eq!(
            text.width_factor()
                .map(cadmpeg_ir::scalar::NonNegativeReal::get),
            Some(1.0)
        );
        assert_eq!(
            text.alignment().map(|alignment| alignment.horizontal),
            Some(3)
        );
        assert_eq!(
            text.alignment().map(|alignment| alignment.vertical),
            Some(3)
        );
        assert_eq!(
            text.color,
            cadmpeg_ir::topology::Color::new(0.0, 0.0, 0.0, 1.0).expect("valid color")
        );
        assert_eq!(
            text.placement().map(|placement| placement.anchor.get()),
            None
        );
        assert_eq!(
            text.placement().map(|placement| placement.rotation.get()),
            None
        );
        assert_eq!(
            (match text.layout {
                crate::records::sketch_geometry::SketchTextLayout::TextexTag {
                    first_reference,
                    ..
                } => first_reference,
                crate::records::sketch_geometry::SketchTextLayout::TxtTag { .. } => None,
            }),
            Some(319)
        );
        assert_eq!(
            (match text.layout {
                crate::records::sketch_geometry::SketchTextLayout::TextexTag {
                    second_reference,
                    ..
                } => second_reference,
                crate::records::sketch_geometry::SketchTextLayout::TxtTag { .. } => None,
            }),
            Some(322)
        );
        assert_eq!(text.raw_bytes, bytes);
    }
}

#[test]
fn sketch_text_stream_decodes_its_text_records() {
    use crate::metastream::{MetaStream, RecordIndexEntry};
    use crate::records::entity_header::{BaseTypeGuid, SegmentTypeData};
    use crate::records::identity::{Located, ReferenceRun};

    let bytes = indexed_sketch_text_record(1);
    let types = (0..32)
        .map(|ordinal| SegmentTypeData {
            byte_offset: 0,
            type_guid: (if ordinal == 31 {
                "E0618268-3A06-450E-9E94-7CF4C2E66802"
            } else {
                "00000000-0000-0000-0000-000000000000"
            })
            .to_owned()
            .try_into()
            .unwrap(),
            type_guid_offset: 0,
            base_type_guid: BaseTypeGuid::Absent,
            version: 3,
            version_offset: 0,
            module: "Geometry".into(),
            entities: ReferenceRun::located(if ordinal == 31 {
                vec![Located {
                    value: 304,
                    offset: 0,
                }]
            } else {
                Vec::new()
            }),
        })
        .collect();
    let meta = MetaStream {
        types,
        records: vec![RecordIndexEntry {
            entity_id: 304,
            bulk_offset: 0,
        }],
        secondary_records: Vec::new(),
    };
    assert_eq!(
        crate::design::decode::sketch::decode_sketch_texts_from_stream(
            &bytes,
            &meta,
            "Design/BulkStream.dat",
            &mut Vec::new(),
        )
        .unwrap()
        .len(),
        1
    );
}

fn indexed_sketch_fixture() -> (
    Vec<u8>,
    crate::metastream::MetaStream,
    usize,
    usize,
    usize,
    usize,
) {
    use crate::metastream::{MetaStream, RecordIndexEntry};
    use crate::records::entity_header::SegmentTypeData;

    const PARENT: u64 = 900;
    const POINT: u64 = 50;
    const CURVE: u64 = 51;
    const TEXT: u64 = 52;
    const COMPANION: u64 = 60;

    let push_ascii = |bytes: &mut Vec<u8>, value: &str| {
        bytes.extend_from_slice(
            &(u32::try_from(value.len()).expect("fixture value fits u32")).to_le_bytes(),
        );
        bytes.extend_from_slice(value.as_bytes());
    };
    let record_prefix = |class_tag: u32, entity_id: u64| {
        let mut bytes = Vec::new();
        push_ascii(&mut bytes, &class_tag.to_string());
        bytes.extend_from_slice(
            &u32::try_from(entity_id)
                .expect("synthetic indexed-record identity")
                .to_le_bytes(),
        );
        bytes.extend_from_slice(&[0; 9]);
        bytes
    };
    let local_reference = |bytes: &mut Vec<u8>, target: u64| {
        bytes.push(1);
        bytes.extend_from_slice(&target.to_le_bytes());
        bytes.extend_from_slice(&[0; 2]);
    };
    let owner_reference = |bytes: &mut Vec<u8>| {
        local_reference(bytes, PARENT);
    };
    let point_record = |x: f64, y: f64| {
        let mut bytes = record_prefix(257, POINT);
        bytes.push(1);
        bytes.extend_from_slice(&1u32.to_le_bytes());
        push_ascii(&mut bytes, "pt_tag");
        push_ascii(&mut bytes, "IntrinsicMetaTypeuint64");
        bytes.extend_from_slice(&500u64.to_le_bytes());
        local_reference(&mut bytes, COMPANION);
        bytes.extend_from_slice(&[0; 7]);
        bytes.extend_from_slice(&x.to_le_bytes());
        bytes.extend_from_slice(&y.to_le_bytes());
        bytes.extend_from_slice(&0.0f64.to_le_bytes());
        bytes.extend_from_slice(&0u64.to_le_bytes());
        bytes.push(1);
        bytes.extend_from_slice(&[0; 12]);
        bytes.extend_from_slice(&1.0f32.to_le_bytes());
        bytes.extend_from_slice(&1.0f32.to_le_bytes());
        bytes.extend_from_slice(&[0, 1, 0, 0, 0]);
        local_reference(&mut bytes, COMPANION);
        owner_reference(&mut bytes);
        bytes
    };
    let curve_record = |start_x: f64| {
        let mut bytes = record_prefix(258, CURVE);
        bytes.push(1);
        bytes.extend_from_slice(&2u32.to_le_bytes());
        push_ascii(&mut bytes, "crv_primary_id");
        push_ascii(&mut bytes, "IntrinsicMetaTypeuint64");
        bytes.extend_from_slice(&700u64.to_le_bytes());
        push_ascii(&mut bytes, "crv_secondary_id");
        push_ascii(&mut bytes, "IntrinsicMetaTypeuint64");
        bytes.extend_from_slice(&0u64.to_le_bytes());
        for value in [
            start_x, 0.0, 0.0, 2.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
        ] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        bytes.extend_from_slice(&[0, 0]);
        bytes.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0]);
        bytes.extend_from_slice(&0u32.to_le_bytes());
        bytes.push(1);
        bytes.extend_from_slice(&0u32.to_le_bytes());
        bytes.push(1);
        bytes.extend_from_slice(&[0; 12]);
        bytes.extend_from_slice(&1.0f32.to_le_bytes());
        bytes.extend_from_slice(&1.0f32.to_le_bytes());
        bytes.push(0);
        bytes.extend_from_slice(&0u32.to_le_bytes());
        owner_reference(&mut bytes);
        bytes
    };
    let text_record = |text: &str| {
        let mut bytes = sketch_text_record(&[("textex_tag", 800)], [None, None], None);
        bytes[4..7].copy_from_slice(b"259");
        bytes[7..11].copy_from_slice(
            &u32::try_from(TEXT)
                .expect("synthetic text record index")
                .to_le_bytes(),
        );
        bytes[11..20].fill(0);
        let old = "path text"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<_>>();
        let new = text
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<_>>();
        assert_eq!(new.len(), old.len());
        let at = bytes
            .windows(old.len())
            .position(|window| window == old)
            .expect("synthetic text payload");
        bytes[at..at + old.len()].copy_from_slice(&new);
        bytes
    };
    let design_type =
        |type_guid: &str, version: u32, module: &str, entity_ids: Vec<u64>| SegmentTypeData {
            byte_offset: 0,
            type_guid: type_guid.to_owned().try_into().expect("type GUID"),
            type_guid_offset: 0,
            base_type_guid: crate::records::entity_header::BaseTypeGuid::Absent,
            version,
            version_offset: 0,
            module: module.into(),
            entities: crate::records::identity::ReferenceRun::located(
                entity_ids
                    .into_iter()
                    .map(|value| crate::records::identity::Located { value, offset: 0 })
                    .collect(),
            ),
        };

    let mut bytes = record_prefix(256, PARENT);
    bytes.extend_from_slice(&point_record(1.0, 2.0));
    bytes.extend_from_slice(&curve_record(1.0));
    bytes.extend_from_slice(&text_record("stale txt"));
    let nested_at = bytes.len();
    bytes.extend_from_slice(&record_prefix(260, PARENT));
    let live_point_at = bytes.len();
    bytes.extend_from_slice(&point_record(7.0, -3.0));
    let live_curve_at = bytes.len();
    bytes.extend_from_slice(&curve_record(5.0));
    let live_text_at = bytes.len();
    bytes.extend_from_slice(&text_record("live text"));
    let companion_at = bytes.len();
    let mut companion = record_prefix(261, COMPANION);
    companion.push(0);
    companion.extend_from_slice(&0u32.to_le_bytes());
    companion.push(0);
    local_reference(&mut companion, POINT);
    bytes.extend_from_slice(&companion);

    let meta = MetaStream {
        types: vec![
            design_type(
                crate::design::decode::sketch::SKETCH_CONTAINER_TYPE_GUID,
                0,
                "Fusion",
                vec![PARENT],
            ),
            design_type(
                "C2CEDAE7-1716-47C1-B7B1-07B70081D0FB",
                10,
                "Geometry",
                vec![POINT],
            ),
            design_type(
                "DCA267ED-D615-4934-B64F-AD805E8003E2",
                2,
                "Geometry",
                vec![CURVE],
            ),
            design_type(
                "E0618268-3A06-450E-9E94-7CF4C2E66802",
                4,
                "Geometry",
                vec![TEXT],
            ),
            design_type(
                "00000000-0000-0000-0000-000000000004",
                0,
                "Fusion",
                Vec::new(),
            ),
            design_type(
                crate::design::decode::sketch::SKETCH_POINT_COMPANION_TYPE.0,
                crate::design::decode::sketch::SKETCH_POINT_COMPANION_TYPE.1,
                crate::design::decode::sketch::SKETCH_POINT_COMPANION_TYPE.2,
                vec![COMPANION],
            ),
            design_type(
                crate::design::decode::sketch::SKETCH_CURVE_BASE_TYPE.0,
                9,
                crate::design::decode::sketch::SKETCH_CURVE_BASE_TYPE.1,
                Vec::new(),
            ),
        ],
        records: vec![
            RecordIndexEntry {
                entity_id: PARENT,
                bulk_offset: 0,
            },
            RecordIndexEntry {
                entity_id: POINT,
                bulk_offset: u64_from_index(live_point_at),
            },
            RecordIndexEntry {
                entity_id: CURVE,
                bulk_offset: u64_from_index(live_curve_at),
            },
            RecordIndexEntry {
                entity_id: TEXT,
                bulk_offset: u64_from_index(live_text_at),
            },
            RecordIndexEntry {
                entity_id: COMPANION,
                bulk_offset: u64_from_index(companion_at),
            },
        ],
        secondary_records: vec![RecordIndexEntry {
            entity_id: PARENT,
            bulk_offset: u64_from_index(nested_at),
        }],
    };

    (
        bytes,
        meta,
        live_point_at,
        live_curve_at,
        live_text_at,
        nested_at,
    )
}

#[test]
fn sketch_records_use_the_primary_index_live_copy() {
    use crate::records::sketch_geometry::SketchCurveGeometry;
    use cadmpeg_ir::math::{Point2, Point3};

    let (bytes, mut meta, live_point_at, live_curve_at, live_text_at, nested_at) =
        indexed_sketch_fixture();
    let points = decode_sketch_points_from_stream(
        &bytes,
        &meta,
        "Design/BulkStream.dat",
        &mut Vec::new(),
        &mut Vec::new(),
    )
    .expect("indexed sketch points");
    assert_eq!(points.len(), 1);
    assert_eq!(points[0].byte_offset, u64_from_index(live_point_at));
    assert_eq!(points[0].coordinates(), Point2::new(70.0, -30.0));
    meta.types[1].type_guid = "00000000-0000-0000-0000-000000000002"
        .to_owned()
        .try_into()
        .expect("type GUID");
    assert!(decode_sketch_points_from_stream(
        &bytes,
        &meta,
        "Design/BulkStream.dat",
        &mut Vec::new(),
        &mut Vec::new()
    )
    .expect("structurally point-shaped foreign type")
    .is_empty());
    meta.types[1].type_guid = crate::design::decode::sketch::CURRENT_SKETCH_POINT_TYPE
        .0
        .to_owned()
        .try_into()
        .expect("type GUID");
    let mut malformed_point = bytes.clone();
    malformed_point[live_point_at + 70] = 0;
    let mut malformed_losses = Vec::new();
    let mut malformed_given_up = Vec::new();
    assert!(decode_sketch_points_from_stream(
        &malformed_point,
        &meta,
        "Design/BulkStream.dat",
        &mut malformed_losses,
        &mut malformed_given_up,
    )
    .expect("an unreadable live point costs only that point")
    .is_empty());
    assert!(malformed_losses.is_empty(), "{malformed_losses:?}");
    assert_eq!(malformed_given_up.len(), 1);

    let curves = decode_sketch_curve_identities_from_stream(
        &bytes,
        &meta,
        "Design/BulkStream.dat",
        &mut Vec::new(),
        &mut Vec::new(),
    )
    .expect("indexed sketch curves");
    assert_eq!(curves.len(), 1);
    assert_eq!(curves[0].byte_offset, u64_from_index(live_curve_at));
    assert!(matches!(
        curves[0].geometry,
        Some(SketchCurveGeometry::Line { start, .. }) if start.get() == Point3::new(50.0, 0.0, 0.0)
    ));

    let texts =
        decode_sketch_texts_from_stream(&bytes, &meta, "Design/BulkStream.dat", &mut Vec::new())
            .expect("indexed sketch texts");
    assert_eq!(texts.len(), 1);
    assert_eq!(texts[0].byte_offset, u64_from_index(live_text_at));
    assert_eq!(texts[0].text, "live text");

    let mut mismatched_primary = bytes.clone();
    mismatched_primary[live_point_at + 7..live_point_at + 11]
        .copy_from_slice(&999u32.to_le_bytes());
    assert!(decode_sketch_points_from_stream(
        &mismatched_primary,
        &meta,
        "Design/BulkStream.dat",
        &mut Vec::new(),
        &mut Vec::new(),
    )
    .unwrap()
    .is_empty());

    let mut mismatched_secondary = bytes;
    mismatched_secondary[nested_at + 7..nested_at + 11].copy_from_slice(&999u32.to_le_bytes());
    let points = decode_sketch_points_from_stream(
        &mismatched_secondary,
        &meta,
        "Design/BulkStream.dat",
        &mut Vec::new(),
        &mut Vec::new(),
    )
    .unwrap();
    assert_eq!(points.len(), 1);
    assert_eq!(points[0].byte_offset, u64_from_index(live_point_at));
    assert_eq!(points[0].coordinates(), Point2::new(70.0, -30.0));
    assert_eq!(points[0].owner_reference, None);
}

#[test]
fn base_members_read_construction_across_versions_and_charge_value_two() {
    use crate::loss::F3dLossCode;

    let (base_bytes, base_meta, _, live_curve_at, _, _) = indexed_sketch_fixture();
    let tail_at = live_curve_at + 133 + 96;
    let tail_end = tail_at + 2 + 12 + 4 + 22 + 4;
    let base_row = base_meta
        .types
        .iter()
        .position(|row| {
            row.type_guid.as_str() == crate::design::decode::sketch::SKETCH_CURVE_BASE_TYPE.0
        })
        .expect("base type row");

    for version in [7u32, 8, 9] {
        for (value, expected, charged) in [(0u32, false, false), (1, true, false), (2, false, true)]
        {
            let mut tail = vec![1, 10, 0, 0, 0, 0, 0, 0, 0, 0, 0];
            tail.extend_from_slice(&[1, 11, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
            match version {
                7 => tail.extend_from_slice(&[u8::try_from(value).unwrap(), 1, 0, 0, 1, 1, 0, 1]),
                8 => {
                    tail.extend_from_slice(&[1, 0, 0, 1, 1, 0]);
                    tail.extend_from_slice(&value.to_le_bytes());
                    tail.push(1);
                }
                9 => {
                    tail.extend_from_slice(&[1, 0, 0, 1, 1, 0, 0]);
                    tail.extend_from_slice(&value.to_le_bytes());
                    tail.push(1);
                }
                other => panic!("unexpected base version {other}"),
            }
            tail.extend_from_slice(&0u32.to_le_bytes());
            tail.push(1);
            tail.extend_from_slice(&[0; 12]);
            tail.extend_from_slice(&1.0f32.to_le_bytes());
            tail.extend_from_slice(&1.0f32.to_le_bytes());
            tail.push(0);
            tail.extend_from_slice(&0u32.to_le_bytes());

            let old_len = u64_from_index(tail_end - tail_at);
            let new_len = u64_from_index(tail.len());
            let mut bytes = base_bytes.clone();
            bytes.splice(tail_at..tail_end, tail);
            let mut meta = base_meta.clone();
            meta.types[base_row].version = version;
            for record in &mut meta.records {
                if record.bulk_offset > u64_from_index(tail_at) {
                    record.bulk_offset = record.bulk_offset + new_len - old_len;
                }
            }
            let mut losses = Vec::new();
            let curves = decode_sketch_curve_identities_from_stream(
                &bytes,
                &meta,
                "Design/BulkStream.dat",
                &mut losses,
                &mut Vec::new(),
            )
            .expect("indexed sketch curves with base members");
            assert_eq!(curves[0].tail_marker, None, "v{version} value {value}");
            assert_eq!(
                curves[0].construction,
                Some(expected),
                "v{version} value {value}"
            );
            let codes = losses
                .iter()
                .map(|loss| loss.code.clone())
                .collect::<Vec<_>>();
            if charged {
                assert_eq!(
                    codes,
                    [F3dLossCode::SketchCurveTailConstructionAssumed.kind()],
                    "v{version} value {value}"
                );
                assert!(losses[0].message.contains("construction value 2"));
            } else {
                assert!(codes.is_empty(), "v{version} value {value}: {losses:?}");
            }
        }
    }
}

#[test]
fn a_planar_tail_that_marks_a_fixed_line_reads_the_fixed_state() {
    let (bytes, meta, _, live_curve_at, _, _) = indexed_sketch_fixture();
    let tail_at = live_curve_at + 133 + 96;
    let tail_end = tail_at + 2 + 12 + 4 + 22 + 4;
    for fixed in [0, 1] {
        let mut tail = Vec::new();
        for reference in [10u32, 11] {
            tail.push(1);
            tail.extend_from_slice(&reference.to_le_bytes());
            tail.extend_from_slice(&[0; 6]);
        }
        tail.extend_from_slice(&[0, 0, fixed, 1, 0, 0, 0]);
        tail.extend_from_slice(&0u32.to_le_bytes());
        tail.push(1);
        tail.extend_from_slice(&0u32.to_le_bytes());
        tail.push(1);
        tail.extend_from_slice(&[0; 12]);
        tail.extend_from_slice(&1.0f32.to_le_bytes());
        tail.extend_from_slice(&1.0f32.to_le_bytes());
        tail.push(0);
        tail.extend_from_slice(&0u32.to_le_bytes());
        let delta = tail.len() - (tail_end - tail_at);
        let mut line = bytes.clone();
        line.splice(tail_at..tail_end, tail);
        let mut line_meta = meta.clone();
        for record in &mut line_meta.records {
            if record.bulk_offset > u64_from_index(tail_at) {
                record.bulk_offset += u64_from_index(delta);
            }
        }
        let mut losses = Vec::new();
        let curves = decode_sketch_curve_identities_from_stream(
            &line,
            &line_meta,
            "Design/BulkStream.dat",
            &mut losses,
            &mut Vec::new(),
        )
        .expect("indexed sketch curves with a two-reference tail");
        assert_eq!(curves[0].tail_marker, None, "fixed byte {fixed}");
        assert_eq!(curves[0].construction, Some(false), "fixed byte {fixed}");
        assert_eq!(curves[0].fixed, Some(fixed == 1), "fixed byte {fixed}");
        assert!(losses.is_empty(), "fixed byte {fixed}: {losses:?}");
    }
}

#[test]
fn sketch_text_record_decodes_typed_content_and_metrics() {
    let bytes = sketch_text_record(
        &[
            ("EntityGenesis", 4),
            ("textex_tag", 109),
            ("txt_tag_base", 305),
        ],
        [Some(307), Some(310)],
        None,
    );
    let text = decode_sketch_text(&bytes).expect("sketch text record");
    assert_eq!(text.record_index, 304);
    assert_eq!(text.owner_reference, 201);
    assert_eq!(text.entity_genesis, Some(4));
    assert_eq!(text.persistent_id, Some(109));
    assert_eq!(text.base_id, Some(305));
    assert_eq!(text.text, "path text");
    assert_eq!(text.font_family, "Arial");
    assert_eq!(text.font_weight, 400);
    // The height is the field after the font family, in centimetres; the width
    // factor is the field before it.
    assert_eq!(text.height.get(), 10.0);
    assert_eq!(
        text.width_factor()
            .map(cadmpeg_ir::scalar::NonNegativeReal::get),
        Some(0.8)
    );
    assert_eq!(
        text.alignment().map(|alignment| alignment.horizontal),
        Some(3)
    );
    assert_eq!(
        text.alignment().map(|alignment| alignment.vertical),
        Some(3)
    );
    // The four f32 after the width factor are red, green, blue, and alpha in
    // that order.
    assert_eq!(
        text.color,
        cadmpeg_ir::topology::Color::new(0.25, 0.5, 0.75, 1.0).expect("valid color")
    );
    assert_eq!(
        (match text.layout {
            crate::records::sketch_geometry::SketchTextLayout::TextexTag {
                first_reference,
                ..
            } => first_reference,
            crate::records::sketch_geometry::SketchTextLayout::TxtTag { .. } => None,
        }),
        Some(307)
    );
    assert_eq!(
        (match text.layout {
            crate::records::sketch_geometry::SketchTextLayout::TextexTag {
                second_reference,
                ..
            } => second_reference,
            crate::records::sketch_geometry::SketchTextLayout::TxtTag { .. } => None,
        }),
        Some(310)
    );
}

#[test]
fn sketch_text_record_refuses_a_colour_component_outside_the_unit_range() {
    let bytes = sketch_text_record(&[("textex_tag", 109)], [None, None], None);
    let mut over = bytes.clone();
    let at = bytes
        .windows(4)
        .position(|window| window == 0.5f32.to_le_bytes())
        .expect("green component");
    over[at..at + 4].copy_from_slice(&1.5f32.to_le_bytes());
    assert!(decode_sketch_text(&over).is_none());
    let mut under = bytes;
    under[at..at + 4].copy_from_slice(&(-0.5f32).to_le_bytes());
    assert!(decode_sketch_text(&under).is_none());
}

#[test]
fn sketch_text_record_decodes_without_the_optional_property_keys() {
    let text = decode_sketch_text(&sketch_text_record(
        &[("textex_tag", 109)],
        [None, None],
        None,
    ))
    .expect("sketch text record");
    assert_eq!(text.entity_genesis, None);
    assert_eq!(text.base_id, None);
    assert_eq!(text.persistent_id, Some(109));
    assert_eq!(
        (match text.layout {
            crate::records::sketch_geometry::SketchTextLayout::TextexTag {
                first_reference,
                ..
            } => first_reference,
            crate::records::sketch_geometry::SketchTextLayout::TxtTag { .. } => None,
        }),
        None
    );
    assert_eq!(
        (match text.layout {
            crate::records::sketch_geometry::SketchTextLayout::TextexTag {
                second_reference,
                ..
            } => second_reference,
            crate::records::sketch_geometry::SketchTextLayout::TxtTag { .. } => None,
        }),
        None
    );
    assert_eq!(text.height.get(), 10.0);
    assert_eq!(
        text.width_factor()
            .map(cadmpeg_ir::scalar::NonNegativeReal::get),
        Some(0.8)
    );
}

#[test]
fn frame_sketch_text_record_takes_its_anchor_and_rotation_from_the_transform() {
    let rotation = std::f64::consts::FRAC_PI_2;
    let text = decode_sketch_text(&sketch_text_record(
        &[("textex_tag", 109), ("txt_tag_base", 305)],
        [None, None],
        Some((2.175, -0.5, rotation)),
    ))
    .expect("sketch text record");
    assert_eq!(text.base_id, Some(305));
    assert_eq!(text.owner_reference, 201);
    // The anchor is the transform's last column in centimetres and the
    // rotation is the angle of its first basis column.
    assert_eq!(
        text.placement().map(|placement| placement.anchor.get()),
        Some(cadmpeg_ir::math::Point2::new(21.75, -5.0))
    );
    assert!(
        (text
            .placement()
            .map(|placement| placement.rotation.get())
            .expect("rotation")
            - rotation)
            .abs()
            < EPS_TEXT_ROTATION
    );
    // Frame text stores 128 more bytes than path text.
    assert_eq!(
        text.raw_bytes.len(),
        sketch_text_record(
            &[("textex_tag", 109), ("txt_tag_base", 305)],
            [None, None],
            None
        )
        .len()
            + 128
    );
}

#[test]
fn path_sketch_text_record_stores_neither_anchor_nor_rotation() {
    let text = decode_sketch_text(&sketch_text_record(
        &[("textex_tag", 109)],
        [None, None],
        None,
    ))
    .expect("sketch text record");
    assert_eq!(
        text.placement().map(|placement| placement.anchor.get()),
        None
    );
    assert_eq!(
        text.placement().map(|placement| placement.rotation.get()),
        None
    );
}

#[test]
fn frame_sketch_text_record_refuses_a_transform_that_is_not_a_planar_rotation() {
    let bytes = sketch_text_record(&[("textex_tag", 109)], [None, None], Some((1.0, 2.0, 0.25)));
    let at = bytes.len() - 128 - 30 - 11;
    // A scaled basis, a third row that is not the identity's, and a bottom row
    // that is not `(0, 0, 0, 1)` each leave the placement.
    for (element, value) in [(0usize, 2.0f64), (10, 0.5), (15, 2.0)] {
        let mut broken = bytes.clone();
        broken[at + element * 8..at + element * 8 + 8].copy_from_slice(&value.to_le_bytes());
        assert!(decode_sketch_text(&broken).is_none());
    }
}

#[test]
fn frame_sketch_text_record_with_a_turned_over_plane_is_mirrored() {
    let bytes = sketch_text_record(&[("textex_tag", 109)], [None, None], Some((1.0, 2.0, 0.0)));
    let at = bytes.len() - 128 - 30 - 11;
    let mut mirrored = bytes.clone();
    for element in [5usize, 10] {
        mirrored[at + element * 8..at + element * 8 + 8].copy_from_slice(&(-1.0f64).to_le_bytes());
    }
    let text = decode_sketch_text(&mirrored).expect("mirrored sketch text record");
    assert_eq!(
        text.placement().map(|placement| placement.anchor.get()),
        None
    );
    assert_eq!(super::super::sketch_text_neutral_state(&text), Some(false));

    // A turned-over plane with a rotation basis is not a rigid placement.
    let mut turned = bytes;
    turned[at + 10 * 8..at + 10 * 8 + 8].copy_from_slice(&(-1.0f64).to_le_bytes());
    assert!(decode_sketch_text(&turned).is_none());
}

#[test]
fn sketch_text_record_refuses_a_flag_byte_that_does_not_repeat_the_text_type() {
    let bytes = sketch_text_record(&[("textex_tag", 109)], [None, None], None);
    // The flag byte sits between the text-type enum and the transform slot,
    // ahead of the trailing run and the owning-sketch reference.
    let at = bytes.len() - 30 - 11 - 1;
    assert_eq!(bytes[at], 1);
    let mut broken = bytes;
    broken[at] = 0;
    assert!(decode_sketch_text(&broken).is_none());
}

#[test]
fn sketch_text_record_refuses_a_payload_that_does_not_end_on_its_owner() {
    let mut bytes = sketch_text_record(&[("textex_tag", 109)], [None, None], None);
    bytes.push(0);
    assert!(decode_sketch_text(&bytes).is_none());
}

#[test]
fn textex_tag_sketch_text_record_admits_four_zero_bytes_before_its_owner() {
    let plain = sketch_text_record(
        &[("textex_tag", 109)],
        [None, None],
        Some((2.175, -0.5, 0.0)),
    );
    let owner_at = plain.len() - 11;
    let mut padded = plain[..owner_at].to_vec();
    padded.extend_from_slice(&[0; 4]);
    padded.extend_from_slice(&plain[owner_at..]);
    let text = decode_sketch_text(&padded).expect("padded sketch text record");
    assert_eq!(text.owner_reference, 201);
    assert_eq!(text.text, "path text");
    assert_eq!(
        text.placement().map(|placement| placement.anchor.get()),
        Some(cadmpeg_ir::math::Point2::new(21.75, -5.0))
    );

    let mut nonzero = padded.clone();
    nonzero[owner_at + 1] = 1;
    assert!(decode_sketch_text(&nonzero).is_none());
    let mut overlong = plain[..owner_at].to_vec();
    overlong.extend_from_slice(&[0; 5]);
    overlong.extend_from_slice(&plain[owner_at..]);
    assert!(decode_sketch_text(&overlong).is_none());
}

#[test]
fn txt_tag_sketch_text_record_decodes_its_anchor_and_metrics() {
    let text = decode_sketch_text(&txt_tag_sketch_text_record(
        &[("EntityGenesis", 4), ("txt_tag", 115)],
        &[261, 262, 263, 264],
        &[261, 262, 263, 264, 261, 262, 263, 264],
        (0.25, -1.5),
    ))
    .expect("sketch text record");
    assert_eq!(text.record_index, 304);
    assert_eq!(text.owner_reference, 201);
    assert_eq!(text.entity_genesis, Some(4));
    assert_eq!(text.persistent_id, Some(115));
    assert_eq!(text.base_id, None);
    assert_eq!(text.text, "sketch text");
    assert_eq!(text.font_family, "Arial");
    assert_eq!(text.font_weight, 400);
    assert_eq!(
        text.placement().map(|placement| placement.rotation.get()),
        Some(0.0)
    );
    assert_eq!(text.height.get(), 5.0);
    // The form stores no width factor, and the anchor is the field pair the
    // other form omits.
    assert_eq!(text.width_factor(), None);
    assert_eq!(text.alignment().map(|alignment| alignment.horizontal), None);
    assert_eq!(text.alignment().map(|alignment| alignment.vertical), None);
    assert_eq!(
        text.placement().map(|placement| placement.anchor.get()),
        Some(cadmpeg_ir::math::Point2::new(2.5, -15.0))
    );
    // The colour closes the twenty-nine-byte run in the same component order
    // as the other form.
    assert_eq!(
        text.color,
        cadmpeg_ir::topology::Color::new(0.0, f64::from(0.3_f32), 1.0, 1.0).expect("valid color")
    );
    assert_eq!(
        (match text.layout {
            crate::records::sketch_geometry::SketchTextLayout::TextexTag {
                first_reference,
                ..
            } => first_reference,
            crate::records::sketch_geometry::SketchTextLayout::TxtTag { .. } => None,
        }),
        None
    );
    assert_eq!(
        (match text.layout {
            crate::records::sketch_geometry::SketchTextLayout::TextexTag {
                second_reference,
                ..
            } => second_reference,
            crate::records::sketch_geometry::SketchTextLayout::TxtTag { .. } => None,
        }),
        None
    );
}

#[test]
fn txt_tag_sketch_text_record_decodes_stored_rotation() {
    let stored_rotation = std::f64::consts::TAU - std::f64::consts::FRAC_PI_6;
    let text = decode_sketch_text(&txt_tag_sketch_text_record_at_with_rotation(
        &[("txt_tag", 115)],
        &[261],
        &[261],
        (0.811_473_722_624_350_2, -1.434_008_059_576_836_5),
        4,
        stored_rotation,
    ))
    .expect("rotated txt_tag");
    assert_eq!(
        text.placement().map(|placement| placement.rotation.get()),
        Some(stored_rotation)
    );
    assert_eq!(
        text.placement().map(|placement| placement.anchor.get()),
        Some(Point2::new(8.114_737_226_243_502, -14.340_080_595_768_365,))
    );
}

#[test]
fn txt_tag_sketch_text_record_decodes_an_empty_reference_run() {
    let text = decode_sketch_text(&txt_tag_sketch_text_record(
        &[("txt_tag", 115), ("txt_tag_base", 305)],
        &[],
        &[],
        (0.0, 0.0),
    ))
    .expect("sketch text record");
    assert_eq!(text.base_id, Some(305));
    assert_eq!(
        text.placement().map(|placement| placement.anchor.get()),
        Some(cadmpeg_ir::math::Point2::new(0.0, 0.0))
    );
}

#[test]
fn txt_tag_sketch_text_record_refuses_a_payload_that_does_not_end_on_its_owner() {
    let mut bytes = txt_tag_sketch_text_record(&[("txt_tag", 115)], &[261], &[261], (0.0, 0.0));
    bytes.push(0);
    assert!(decode_sketch_text(&bytes).is_none());
}

#[test]
fn sketch_text_record_refuses_a_property_block_without_an_identity_key() {
    assert!(decode_sketch_text(&txt_tag_sketch_text_record(
        &[("txt_tag_base", 305)],
        &[261],
        &[261],
        (0.0, 0.0),
    ))
    .is_none());
    assert!(decode_sketch_text(&sketch_text_record(
        &[("txt_tag_base", 305)],
        [None, None],
        None
    ))
    .is_none());
}

#[test]
fn a_txt_tag_sketch_text_record_below_the_identity_key_version_stores_no_identity() {
    let text = decode_sketch_text_at(
        &txt_tag_sketch_text_record_at(&[("txt_tag_base", 300)], &[261], &[261], (0.25, -1.5), 3),
        3,
    )
    .expect("sketch text record");
    assert_eq!(text.class_version, 3);
    assert_eq!(text.persistent_id, None);
    assert_eq!(text.base_id, Some(300));
    assert_eq!(text.text, "sketch text");
    assert_eq!(
        text.placement().map(|placement| placement.anchor.get()),
        Some(cadmpeg_ir::math::Point2::new(2.5, -15.0))
    );
}

#[test]
fn the_txt_tag_anchor_run_widens_with_the_class_version() {
    // The run between the anchor and the text string is ten bytes at class
    // version 3 and eleven from class version 4, so a record read at the other version's
    // width does not end on its owning-sketch reference.
    for (written, read) in [(3u32, 4u32), (4, 3)] {
        assert!(decode_sketch_text_at(
            &txt_tag_sketch_text_record_at(
                &[("txt_tag", 115)],
                &[261],
                &[261],
                (0.0, 0.0),
                written
            ),
            read,
        )
        .is_none());
    }
}

/// One curve of a `txt_tag` glyph outline: two zero bytes, the degree, the fit
/// tolerance, the knot, weight, and control-point arrays, an f64, two Boolean
/// bytes, and the parameter interval.
fn txt_tag_outline_curve(degree: u32, knots: &[f64], points: &[[f64; 3]]) -> Vec<u8> {
    txt_tag_outline_curve_with_weights(degree, knots, &[], points)
}

fn txt_tag_outline_curve_with_weights(
    degree: u32,
    knots: &[f64],
    weights: &[f64],
    points: &[[f64; 3]],
) -> Vec<u8> {
    let mut bytes = vec![0; 2];
    bytes.extend_from_slice(&degree.to_le_bytes());
    bytes.extend_from_slice(&[0x95, 0xd6, 0x26, 0xe8, 0x0b, 0x2e, 0x11, 0x3e]);
    let push_header = |bytes: &mut Vec<u8>, count: usize| {
        let count = u32::try_from(count).expect("fixture value fits u32");
        bytes.extend_from_slice(&count.to_le_bytes());
        bytes.extend_from_slice(&count.to_le_bytes());
        bytes.extend_from_slice(&8u32.to_le_bytes());
    };
    push_header(&mut bytes, knots.len());
    for knot in knots {
        bytes.extend_from_slice(&knot.to_le_bytes());
    }
    push_header(&mut bytes, weights.len());
    for weight in weights {
        bytes.extend_from_slice(&weight.to_le_bytes());
    }
    push_header(&mut bytes, points.len());
    for coordinate in points.iter().flatten() {
        bytes.extend_from_slice(&coordinate.to_le_bytes());
    }
    bytes.extend_from_slice(&1.0e-12f64.to_le_bytes());
    bytes.extend_from_slice(&[1, 1]);
    bytes.extend_from_slice(&knots[0].to_le_bytes());
    bytes.extend_from_slice(&knots[knots.len() - 1].to_le_bytes());
    bytes
}

/// A `txt_tag` glyph outline: the counted curve blocks and `lines` counted
/// 48-byte lines.
fn txt_tag_outline(curves: &[Vec<u8>], lines: u32) -> Vec<u8> {
    let mut bytes = u32::try_from(curves.len())
        .expect("fixture value fits u32")
        .to_le_bytes()
        .to_vec();
    for curve in curves {
        bytes.extend_from_slice(curve);
    }
    bytes.extend_from_slice(&lines.to_le_bytes());
    for line in 0..lines {
        for value in [f64::from(line), 0.5, 0.0, 0.25, 0.0, 0.0] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
    }
    bytes
}

/// A `txt_tag` record with `outline` stored between the eight-byte lane that
/// follows its anchor and the two zero bytes ahead of its text.
fn txt_tag_sketch_text_record_with_outline(outline: &[u8]) -> Vec<u8> {
    let mut bytes =
        txt_tag_sketch_text_record_at(&[("txt_tag_base", 300)], &[261], &[261], (0.25, -1.5), 3);
    let mut text = Vec::new();
    lp_utf16(&mut text, "sketch text");
    let text_at = bytes
        .windows(text.len())
        .position(|window| window == text)
        .expect("fixture text string");
    bytes.splice(text_at - 2..text_at - 2, outline.iter().copied());
    bytes
}

const OUTLINE_KNOTS: [f64; 8] = [0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
const OUTLINE_POINTS: [[f64; 3]; 4] = [
    [0.0, 0.0, 0.0],
    [0.1, 0.2, 0.0],
    [0.3, 0.2, 0.0],
    [0.4, 0.0, 0.0],
];

#[test]
fn a_class_version_two_txt_tag_record_stores_its_glyph_outline_ahead_of_the_text() {
    let curve = txt_tag_outline_curve(3, &OUTLINE_KNOTS, &OUTLINE_POINTS);
    let rational = txt_tag_outline_curve_with_weights(
        3,
        &OUTLINE_KNOTS,
        &[1.0, 0.5, 0.5, 1.0],
        &OUTLINE_POINTS,
    );
    for outline in [
        txt_tag_outline(&[curve.clone(), rational], 3),
        txt_tag_outline(&[curve.clone()], 0),
        txt_tag_outline(&[], 2),
        txt_tag_outline(&[], 0),
    ] {
        let bytes = txt_tag_sketch_text_record_with_outline(&outline);
        let text = decode_sketch_text_at(&bytes, 2).expect("class-version-2 sketch text");
        assert_eq!(text.class_version, 2);
        assert_eq!(text.persistent_id, None);
        assert_eq!(text.base_id, Some(300));
        assert_eq!(text.text, "sketch text");
        assert_eq!(text.font_family, "Arial");
        assert_eq!(text.font_weight, 400);
        assert_eq!(text.owner_reference, 201);
        assert_eq!(
            text.placement().map(|placement| placement.anchor.get()),
            Some(cadmpeg_ir::math::Point2::new(2.5, -15.0))
        );
        assert!(decode_sketch_text_at(&bytes, 3).is_none());
    }
}

#[test]
fn a_class_version_two_txt_tag_record_requires_its_outline_counts() {
    let plain =
        txt_tag_sketch_text_record_at(&[("txt_tag_base", 300)], &[261], &[261], (0.25, -1.5), 3);
    assert!(decode_sketch_text_at(&plain, 3).is_some());
    assert!(decode_sketch_text_at(&plain, 2).is_none());
}

#[test]
fn a_txt_tag_outline_curve_outside_its_block_form_is_refused() {
    let curve = txt_tag_outline_curve(3, &OUTLINE_KNOTS, &OUTLINE_POINTS);
    let decodes = |curve: &[u8], lines: u32| {
        let outline = txt_tag_outline(&[curve.to_vec()], lines);
        decode_sketch_text_at(&txt_tag_sketch_text_record_with_outline(&outline), 2).is_some()
    };
    assert!(decodes(&curve, 1));

    let mut prefixed = curve.clone();
    prefixed[1] = 1;
    assert!(!decodes(&prefixed, 1));

    // Knot-array element size at offset 22: head 14, count 4, capacity 4.
    let mut element_size = curve.clone();
    element_size[22] = 4;
    assert!(!decodes(&element_size, 1));

    // Knot-array capacity at offset 18, after the count 8 at offset 14.
    let mut capacity = curve.clone();
    capacity[18..22].copy_from_slice(&9u32.to_le_bytes());
    assert!(decodes(&capacity, 1));
    capacity[18..22].copy_from_slice(&7u32.to_le_bytes());
    assert!(!decodes(&capacity, 1));

    let mut token = curve.clone();
    token[6] = 0x96;
    assert!(!decodes(&token, 1));

    assert!(!decodes(
        &txt_tag_outline_curve(2, &OUTLINE_KNOTS, &OUTLINE_POINTS),
        1
    ));
    assert!(!decodes(
        &txt_tag_outline_curve(3, &OUTLINE_KNOTS[1..], &OUTLINE_POINTS),
        1
    ));

    for flag_at in [curve.len() - 18, curve.len() - 17] {
        let mut flag = curve.clone();
        flag[flag_at] = 2;
        assert!(!decodes(&flag, 1));
    }

    for span_at in [curve.len() - 16, curve.len() - 8] {
        let mut span = curve.clone();
        span[span_at..span_at + 8].copy_from_slice(&0.5f64.to_le_bytes());
        assert!(!decodes(&span, 1));
    }
    let mut negative_zero = curve.clone();
    let first_at = curve.len() - 16;
    negative_zero[first_at..first_at + 8].copy_from_slice(&(-0.0f64).to_le_bytes());
    assert!(decodes(&negative_zero, 1));

    assert!(!decodes(
        &txt_tag_outline_curve_with_weights(3, &OUTLINE_KNOTS, &[1.0], &OUTLINE_POINTS),
        1
    ));
    assert!(!decodes(
        &txt_tag_outline_curve(0, &OUTLINE_KNOTS[..5], &OUTLINE_POINTS),
        1
    ));

    // A curve count one above the stored blocks reads the line count as a curve.
    let mut outline = txt_tag_outline(std::slice::from_ref(&curve), 1);
    outline[0] = 2;
    assert!(decode_sketch_text_at(&txt_tag_sketch_text_record_with_outline(&outline), 2).is_none());
    let mut outline = txt_tag_outline(std::slice::from_ref(&curve), 1);
    let line_count_at = 4 + curve.len();
    outline[line_count_at + 3] = 1;
    assert!(decode_sketch_text_at(&txt_tag_sketch_text_record_with_outline(&outline), 2).is_none());
}

#[test]
fn a_txt_tag_outline_stores_its_members_in_the_specified_order() {
    let mut outline = Vec::new();
    let u32_le = |bytes: &mut Vec<u8>, value: u32| bytes.extend_from_slice(&value.to_le_bytes());
    let f64_le = |bytes: &mut Vec<u8>, values: &[f64]| {
        for value in values {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
    };
    // Curve count, then one curve block.
    u32_le(&mut outline, 1);
    outline.extend_from_slice(&[0, 0]);
    u32_le(&mut outline, 1);
    outline.extend_from_slice(&[0x95, 0xd6, 0x26, 0xe8, 0x0b, 0x2e, 0x11, 0x3e]);
    // Knots: count 4, capacity 6, element size 8.
    for header in [4, 6, 8] {
        u32_le(&mut outline, header);
    }
    f64_le(&mut outline, &[2.0, 2.0, 5.0, 5.0]);
    // Weights: count 2, capacity 2, element size 8.
    for header in [2, 2, 8] {
        u32_le(&mut outline, header);
    }
    f64_le(&mut outline, &[1.0, 0.75]);
    // Control points: count 2, capacity 3, element size 8.
    for header in [2, 3, 8] {
        u32_le(&mut outline, header);
    }
    f64_le(&mut outline, &[0.5, 1.5, 0.0, 2.5, 3.5, 0.0]);
    // The f64, the two Boolean bytes, and the first and last knot.
    f64_le(&mut outline, &[1.0e-12]);
    outline.extend_from_slice(&[1, 0]);
    f64_le(&mut outline, &[2.0, 5.0]);
    // Line count, then one line: start point and vector to the end point.
    u32_le(&mut outline, 1);
    f64_le(&mut outline, &[0.5, 1.5, 0.0, 2.0, 2.0, 0.0]);
    assert_eq!(
        outline.len(),
        4 + 14 + 3 * 12 + 4 * 8 + 2 * 8 + 2 * 24 + 26 + 4 + 48
    );

    let bytes = txt_tag_sketch_text_record_with_outline(&outline);
    let text = decode_sketch_text_at(&bytes, 2).expect("class-version-2 sketch text");
    assert_eq!(text.text, "sketch text");
    assert_eq!(text.owner_reference, 201);

    // The first knot and the last knot close the block in that order.
    let mut swapped = outline.clone();
    let span_at = outline.len() - 4 - 48 - 16;
    swapped[span_at..span_at + 8].copy_from_slice(&5.0f64.to_le_bytes());
    swapped[span_at + 8..span_at + 16].copy_from_slice(&2.0f64.to_le_bytes());
    assert!(decode_sketch_text_at(&txt_tag_sketch_text_record_with_outline(&swapped), 2).is_none());
}

#[test]
fn a_class_version_two_txt_tag_outline_ends_on_two_zero_bytes() {
    let outline = txt_tag_outline(&[], 1);
    let mut bytes = txt_tag_sketch_text_record_with_outline(&outline);
    assert!(decode_sketch_text_at(&bytes, 2).is_some());
    let mut text = Vec::new();
    lp_utf16(&mut text, "sketch text");
    let text_at = bytes
        .windows(text.len())
        .position(|window| window == text)
        .expect("fixture text string");
    bytes[text_at - 1] = 1;
    assert!(decode_sketch_text_at(&bytes, 2).is_none());
}

/// Build one sketch-text record: `properties` are the property-block keys in
/// stream order, `slots` says whether each parameter-reference member is
/// written, and `frame` gives the anchor in centimetres and the rotation in
/// radians of a frame text's placement transform, or `None` for path text,
/// which stores no transform.
fn sketch_text_record(
    properties: &[(&str, u64)],
    slots: [Option<u32>; 2],
    frame: Option<(f64, f64, f64)>,
) -> Vec<u8> {
    let mut bytes = Vec::new();
    let push_ascii = |bytes: &mut Vec<u8>, value: &str| {
        bytes.extend_from_slice(
            &(u32::try_from(value.len()).expect("fixture value fits u32")).to_le_bytes(),
        );
        bytes.extend_from_slice(value.as_bytes());
    };
    push_ascii(&mut bytes, "329");
    bytes.extend_from_slice(&304u64.to_le_bytes());
    bytes.extend_from_slice(&[0; 5]);
    bytes.push(1);
    bytes.extend_from_slice(
        &(u32::try_from(properties.len()).expect("fixture value fits u32")).to_le_bytes(),
    );
    for (key, value) in properties {
        push_ascii(&mut bytes, key);
        push_ascii(&mut bytes, "IntrinsicMetaTypeuint64");
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.push(1);
    bytes.extend_from_slice(&0.8f64.to_le_bytes());
    for component in [0.25f32, 0.5, 0.75, 1.0] {
        bytes.extend_from_slice(&component.to_le_bytes());
    }
    lp_utf16(&mut bytes, "Arial");
    bytes.push(0);
    bytes.extend_from_slice(&1.0f64.to_le_bytes());
    if let Some(reference) = slots[0] {
        push_reference(&mut bytes, reference);
        bytes.extend_from_slice(&[0; 6]);
    }
    bytes.extend_from_slice(&3u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 3]);
    lp_utf16(&mut bytes, "path text");
    if let Some(reference) = slots[1] {
        push_reference(&mut bytes, reference);
        bytes.extend_from_slice(&[0; 6]);
    }
    bytes.extend_from_slice(&3u32.to_le_bytes());
    bytes.push(0);
    bytes.extend_from_slice(&400i32.to_le_bytes());
    bytes.extend_from_slice(&u32::from(frame.is_none()).to_le_bytes());
    bytes.push(u8::from(frame.is_none()));
    if let Some((anchor_u, anchor_v, rotation)) = frame {
        // A planar rigid placement: the 2x2 rotation basis, the anchor in the
        // last column, and the identity's third row and column.
        let (sin, cos) = rotation.sin_cos();
        for element in [
            cos, -sin, 0.0, anchor_u, sin, cos, 0.0, anchor_v, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0,
            1.0,
        ] {
            bytes.extend_from_slice(&element.to_le_bytes());
        }
    }
    bytes.extend_from_slice(&[0; 30]);
    push_reference(&mut bytes, 201);
    bytes.extend_from_slice(&[0; 6]);
    bytes
}

/// Build the indexed Design form of a `textex_tag` record. Its header carries
/// a u32 record index and a nine-byte zero entity lane, and its class tail ends
/// after the fixed frame suffix and owning-sketch reference.
fn indexed_sketch_text_record(text_type: u32) -> Vec<u8> {
    let mut bytes = Vec::new();
    let push_ascii = |bytes: &mut Vec<u8>, value: &str| {
        bytes.extend_from_slice(
            &(u32::try_from(value.len()).expect("fixture value fits u32")).to_le_bytes(),
        );
        bytes.extend_from_slice(value.as_bytes());
    };
    let push_padded_reference = |bytes: &mut Vec<u8>, reference: u32| {
        push_reference(bytes, reference);
        bytes.extend_from_slice(&[0; 6]);
    };
    push_ascii(&mut bytes, "287");
    bytes.extend_from_slice(&304u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 9]);
    bytes.push(1);
    bytes.extend_from_slice(&2u32.to_le_bytes());
    for (key, value) in [("EntityGenesis", 0u64), ("textex_tag", 117)] {
        push_ascii(&mut bytes, key);
        push_ascii(&mut bytes, "IntrinsicMetaTypeuint64");
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.push(0);
    bytes.extend_from_slice(&1.0f64.to_le_bytes());
    for component in [0.0f32, 0.0, 0.0, 1.0] {
        bytes.extend_from_slice(&component.to_le_bytes());
    }
    lp_utf16(&mut bytes, "Arial");
    bytes.push(0);
    bytes.extend_from_slice(&0.6f64.to_le_bytes());
    push_padded_reference(&mut bytes, 319);
    bytes.extend_from_slice(&3u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 3]);
    lp_utf16(&mut bytes, "B6 Probe 47");
    push_padded_reference(&mut bytes, 322);
    bytes.extend_from_slice(&3u32.to_le_bytes());
    bytes.push(0);
    bytes.extend_from_slice(&400i32.to_le_bytes());
    bytes.extend_from_slice(&text_type.to_le_bytes());
    bytes.extend_from_slice(&1u32.to_le_bytes());
    bytes.extend_from_slice(&256u32.to_le_bytes());
    bytes.extend_from_slice(&0u32.to_le_bytes());
    bytes.extend_from_slice(&0u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 2]);
    bytes.extend_from_slice(&1.0f32.to_le_bytes());
    bytes.extend_from_slice(&1.0f32.to_le_bytes());
    bytes.extend_from_slice(&[0; 5]);
    push_padded_reference(&mut bytes, 227);
    bytes
}

/// An indexed record that closes with the legacy class tail: the text-type
/// discriminator, the flag byte that repeats it, `matrix` when present, the
/// thirty-byte trailing run, and the padded owner reference. The fixed suffix
/// and padded owner reference of the plain indexed fixture are 42 bytes.
fn indexed_sketch_text_record_with_class_tail(
    text_type: u32,
    matrix: Option<[f64; 16]>,
) -> Vec<u8> {
    let mut bytes = indexed_sketch_text_record(text_type);
    bytes.truncate(bytes.len() - 42);
    bytes.push(u8::try_from(text_type).unwrap());
    for value in matrix.into_iter().flatten() {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.extend_from_slice(&0u32.to_le_bytes());
    bytes.push(1);
    for value in [0.0f32, 0.0, 0.0, 1.0, 1.0] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.extend_from_slice(&0u32.to_le_bytes());
    bytes.push(0);
    push_reference(&mut bytes, 227);
    bytes.extend_from_slice(&[0; 6]);
    bytes
}

#[rustfmt::skip]
const TRANSLATED_FRAME: [f64; 16] = [
    1.0, 0.0, 0.0, 0.0,
    0.0, 1.0, 0.0, 5.0,
    0.0, 0.0, 1.0, 0.0,
    0.0, 0.0, 0.0, 1.0,
];

#[test]
fn indexed_frame_text_reads_the_placement_of_a_legacy_class_tail() {
    #[rustfmt::skip]
    let rotated = [
        0.0, -1.0, 0.0, 1.0,
        1.0, 0.0, 0.0, 2.0,
        0.0, 0.0, 1.0, 0.0,
        0.0, 0.0, 0.0, 1.0,
    ];
    for (matrix, anchor, rotation) in [
        (TRANSLATED_FRAME, [0.0, 50.0], 0.0),
        (rotated, [10.0, 20.0], std::f64::consts::FRAC_PI_2),
    ] {
        let bytes = indexed_sketch_text_record_with_class_tail(0, Some(matrix));
        let text = decode_sketch_text_at(&bytes, 3).expect("indexed text with a class tail");
        let placement = text.placement().expect("stored placement");
        let point = placement.anchor.get();
        assert_eq!([point.u, point.v], anchor);
        assert!((placement.rotation.get() - rotation).abs() < 1.0e-12);
        assert_eq!(text.owner_reference, 227);
        assert_eq!(text.text, "B6 Probe 47");
        assert_eq!(text.raw_bytes, bytes);
        assert_eq!(
            crate::design::decode::sketch::sketch_text_neutral_state(&text),
            Some(true)
        );
    }
}

#[test]
fn indexed_frame_text_with_a_mirrored_transform_has_no_placement() {
    #[rustfmt::skip]
    let mirrored = [
        1.0, 0.0, 0.0, 0.0,
        0.0, -1.0, 0.0, 0.0,
        0.0, 0.0, -1.0, 0.0,
        0.0, 0.0, 0.0, 1.0,
    ];
    let bytes = indexed_sketch_text_record_with_class_tail(0, Some(mirrored));
    let text = decode_sketch_text_at(&bytes, 3).expect("indexed text with a mirrored transform");
    assert!(text.placement().is_none());
    assert_eq!(
        crate::design::decode::sketch::sketch_text_neutral_state(&text),
        Some(false)
    );
}

#[test]
fn indexed_path_text_keeps_the_fixed_suffix_rule() {
    // A path text is read through the fixed suffix alone: a negative scale
    // refuses the record.
    let mut bytes = indexed_sketch_text_record(1);
    let scale_at = bytes.len() - 11 - 5 - 8;
    bytes[scale_at..scale_at + 4].copy_from_slice(&(-1.0f32).to_le_bytes());
    assert!(decode_sketch_text_at(&bytes, 3).is_none());
}

#[test]
fn an_indexed_class_tail_is_refused_with_a_misplaced_or_non_rigid_transform() {
    assert!(decode_sketch_text_at(
        &indexed_sketch_text_record_with_class_tail(1, Some(TRANSLATED_FRAME)),
        3
    )
    .is_none());
    assert!(
        decode_sketch_text_at(&indexed_sketch_text_record_with_class_tail(0, None), 3).is_none()
    );
    let mut flagged = indexed_sketch_text_record_with_class_tail(0, Some(TRANSLATED_FRAME));
    let flag_at = flagged.len() - 11 - 30 - 128 - 1;
    flagged[flag_at] = 1;
    assert!(decode_sketch_text_at(&flagged, 3).is_none());
    let mut scaled = TRANSLATED_FRAME;
    scaled[0] = 2.0;
    assert!(decode_sketch_text_at(
        &indexed_sketch_text_record_with_class_tail(0, Some(scaled)),
        3
    )
    .is_none());
}

/// Decode one sketch-text record at `class_version`, the version its Design
/// `MetaStream` type table gives its class.
fn decode_sketch_text_at(
    bytes: &[u8],
    class_version: u32,
) -> Option<crate::records::sketch_geometry::SketchText> {
    crate::design::decode::sketch::decode_sketch_text_record(
        bytes,
        "Design/BulkStream.dat",
        crate::records::references::DesignClassTag::try_from("329".to_owned()).unwrap(),
        class_version,
        304,
        7,
    )
    .unwrap()
}

/// Decode one sketch-text record at the class version that writes an identity
/// key and the wider anchor run.
fn decode_sketch_text(bytes: &[u8]) -> Option<crate::records::sketch_geometry::SketchText> {
    decode_sketch_text_at(bytes, 4)
}

/// Build one sketch-text record in the `txt_tag` identity form: `properties`
/// are the property-block keys in stream order, `frame` is the leading block's
/// reference run, `run` is the counted reference run after the text, `anchor`
/// is the text anchor point in centimetres, and `class_version` selects the
/// width of the run between the anchor and the text string.
fn txt_tag_sketch_text_record_at(
    properties: &[(&str, u64)],
    frame: &[u32],
    run: &[u32],
    anchor: (f64, f64),
    class_version: u32,
) -> Vec<u8> {
    txt_tag_sketch_text_record_at_with_rotation(properties, frame, run, anchor, class_version, 0.0)
}

fn txt_tag_sketch_text_record_at_with_rotation(
    properties: &[(&str, u64)],
    frame: &[u32],
    run: &[u32],
    anchor: (f64, f64),
    class_version: u32,
    rotation: f64,
) -> Vec<u8> {
    let mut bytes = Vec::new();
    let push_ascii = |bytes: &mut Vec<u8>, value: &str| {
        bytes.extend_from_slice(
            &(u32::try_from(value.len()).expect("fixture value fits u32")).to_le_bytes(),
        );
        bytes.extend_from_slice(value.as_bytes());
    };
    let push_padded_reference = |bytes: &mut Vec<u8>, reference: u32| {
        push_reference(bytes, reference);
        bytes.extend_from_slice(&[0; 6]);
    };
    push_ascii(&mut bytes, "329");
    bytes.extend_from_slice(&304u64.to_le_bytes());
    bytes.extend_from_slice(&0u32.to_le_bytes());
    // The leading block: a reference and a u32 per entry.
    bytes.push(1);
    bytes.extend_from_slice(
        &(u32::try_from(frame.len()).expect("fixture value fits u32")).to_le_bytes(),
    );
    for reference in frame {
        push_padded_reference(&mut bytes, *reference);
        bytes.extend_from_slice(&[0; 4]);
    }
    bytes.push(1);
    bytes.extend_from_slice(
        &(u32::try_from(properties.len()).expect("fixture value fits u32")).to_le_bytes(),
    );
    for (key, value) in properties {
        push_ascii(&mut bytes, key);
        push_ascii(&mut bytes, "IntrinsicMetaTypeuint64");
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.extend_from_slice(&rotation.to_le_bytes());
    // Five bytes separate the rotation from the four f32 RGBA components.
    bytes.extend_from_slice(&[0; 5]);
    for component in [0.0f32, 0.3, 1.0, 1.0] {
        bytes.extend_from_slice(&component.to_le_bytes());
    }
    lp_utf16(&mut bytes, "Arial");
    bytes.extend_from_slice(&0.5f64.to_le_bytes());
    bytes.extend_from_slice(&[0; 2]);
    bytes.extend_from_slice(&anchor.0.to_le_bytes());
    bytes.extend_from_slice(&anchor.1.to_le_bytes());
    bytes.extend_from_slice(&vec![0u8; if class_version < 4 { 10 } else { 11 }]);
    lp_utf16(&mut bytes, "sketch text");
    bytes.extend_from_slice(
        &(u32::try_from(run.len()).expect("fixture value fits u32")).to_le_bytes(),
    );
    for reference in run {
        push_padded_reference(&mut bytes, *reference);
    }
    let mut member_run = [0; 15];
    member_run[3..7].copy_from_slice(&400i32.to_le_bytes());
    bytes.extend_from_slice(&member_run);
    bytes.extend_from_slice(&[0; 30]);
    push_padded_reference(&mut bytes, 201);
    bytes
}

/// Build one `txt_tag` sketch-text record at the class version that writes an
/// identity key and the wider anchor run.
fn txt_tag_sketch_text_record(
    properties: &[(&str, u64)],
    frame: &[u32],
    run: &[u32],
    anchor: (f64, f64),
) -> Vec<u8> {
    txt_tag_sketch_text_record_at(properties, frame, run, anchor, 4)
}
