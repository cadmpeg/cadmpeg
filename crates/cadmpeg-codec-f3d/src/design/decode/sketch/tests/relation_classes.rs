// SPDX-License-Identifier: Apache-2.0

mod cast_limits;

use crate::design::decode::sketch::{
    admit_sketch_relation, decode_pattern_definition, parse_classed_sketch_relation,
    rectangular_pattern_flags, SketchRelationClass,
};
use crate::records::sketch_relations::SketchPatternDefinition;
use crate::test_support::push_reference_u64;
use cadmpeg_core::serde_erase::json;

/// The class-298 design record header of `record_index`.
fn relation_header(record_index: u32) -> crate::records::decal::DesignRecordHeader {
    crate::records::decal::DesignRecordHeader {
        id: format!("f3d:BulkStream.dat:design-record-header#{record_index}"),
        record_index,
        class_tag: "298".to_owned().try_into().unwrap(),
        byte_offset: 0,
    }
}

#[test]
fn skipped_relations_of_a_known_class_give_up_their_frames_and_keep_their_sibling() {
    use crate::design::decode::sketch::{decode_sketch_relation_or_give_up, RELATION_TYPE_GUID};

    // A truncated frame and a frame with nonzero padding of a known class
    // admit no relation and each give up its frame; the readable relation
    // is admitted.
    let mut padded = relation_record(&[(300, 0)], &[], 201, 1, &[300]);
    padded.push(1);
    let padded_len = padded.len();
    let mut records = Vec::new();
    let mut given_up = Vec::new();
    for (index, mut payload) in [
        (
            7u32,
            relation_record(&[(300, 0)], &[], 201, 1, &[300])[..20].to_vec(),
        ),
        (9, padded),
        (8, relation_record(&[(300, 0)], &[], 201, 1, &[300])),
    ] {
        payload[7..11].copy_from_slice(&index.to_le_bytes());
        let header = relation_header(index);
        decode_sketch_relation_or_give_up(
            &mut records,
            "BulkStream.dat",
            &header,
            &payload,
            (RELATION_TYPE_GUID, 1),
            (&mut 0, &mut given_up),
        )
        .unwrap();
    }
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].record_index, 8);
    assert!(given_up
        .iter()
        .all(|frame| frame.reason().0 == cadmpeg_ir::unknown::part::Cause::Undecoded));
    // §3.3: each given-up relation hands over its frame.
    assert_eq!(
        given_up
            .iter()
            .map(|frame| frame.span().1.len())
            .collect::<Vec<_>>(),
        [20, padded_len]
    );
}

#[test]
fn a_stream_with_final_byte_one_relations_names_the_assumption_once() {
    use crate::design::decode::sketch::{OFFSET_RELATION_TYPE_GUID, TANGENT_RELATION_TYPE_GUID};
    use crate::records::decal::DesignRecordHeader;
    use std::io::{Cursor, Write};

    const STREAM: &str = "FusionAssetName[Active]/Design1/BulkStream.dat";
    // An offset relation read through its record header and a tangency
    // relation read through its primary frame, each ending in `1`.
    let mut bulk = relation_record(&[(300, 0), (301, 0)], &[], 201, 0x20_0000_0000, &[300, 301]);
    *bulk.last_mut().unwrap() = 1;
    let tangent_at = bulk.len();
    let mut tangent = relation_record(&[(300, 1), (301, 1)], &[1, 0, 1], 201, 0x100, &[300, 301]);
    tangent[4..7].copy_from_slice(b"257");
    tangent[7..11].copy_from_slice(&8u32.to_le_bytes());
    *tangent.last_mut().unwrap() = 1;
    bulk.extend_from_slice(&tangent);
    let meta = crate::test_support::streams_fixture::design_metastream_with_records(
        &[
            (OFFSET_RELATION_TYPE_GUID, "", 0, "MSketch", &[7]),
            (TANGENT_RELATION_TYPE_GUID, "", 0, "MSketch", &[8]),
        ],
        &[(7, 0), (8, u64::try_from(tangent_at).unwrap())],
    );
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let stored = cadmpeg_container::member_options(zip::CompressionMethod::Stored);
    crate::test_support::manifest_fixture::write_synthetic_manifests(&mut zip, stored);
    zip.start_file(STREAM, stored).unwrap();
    zip.write_all(&bulk).unwrap();
    zip.start_file("FusionAssetName[Active]/Design1/MetaStream.dat", stored)
        .unwrap();
    zip.write_all(&meta).unwrap();
    let archive = zip.finish().unwrap().into_inner();
    let header = DesignRecordHeader {
        id: format!(
            "{}:design-record-header#0",
            crate::ids::native_scope(STREAM)
        ),
        record_index: 7,
        class_tag: "256".to_owned().try_into().unwrap(),
        byte_offset: 0,
    };
    crate::test_support::zip_fixture::with_scan(&archive, |scan| {
        let mut losses = Vec::new();
        let mut given_up = Vec::new();
        let relations = crate::design::decode::sketch::decode_sketch_relations(
            scan,
            &[header],
            &mut losses,
            &mut given_up,
        )
        .unwrap();
        let mut indices = relations
            .iter()
            .map(|relation| relation.record_index)
            .collect::<Vec<_>>();
        indices.sort_unstable();
        assert_eq!(indices, [7, 8]);
        assert!(given_up.is_empty());
        let [loss] = losses.as_slice() else {
            panic!("one loss note for the stream");
        };
        assert_eq!(
            loss.code,
            crate::loss::F3dLossCode::SketchRelationFinalByteAssumed.kind()
        );
        assert!(
            loss.message.starts_with("2 sketch relation(s)"),
            "{}",
            loss.message
        );
    });
}

fn tested_parse_classed_sketch_relation(
    payload: &[u8],
    class: SketchRelationClass,
) -> Option<crate::design::decode::sketch::ParsedSketchRelation> {
    parse_classed_sketch_relation(payload, class).unwrap()
}

/// One absent reference.
fn push_absent_reference(out: &mut Vec<u8>) {
    out.push(0);
}

/// The relation record layout around `body`: the header, the member run,
/// `body`, `ParentNode`, the u64 mask and the return run.
pub(super) fn relation_frame(
    members: &[(u32, u32)],
    body: &[u8],
    owner: u32,
    mask: u64,
    returns: &[u32],
) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&3u32.to_le_bytes());
    out.extend_from_slice(b"298");
    out.extend_from_slice(&7u32.to_le_bytes());
    out.extend_from_slice(&[0u8; 8]);
    out.push(1);
    out.extend_from_slice(
        &u32::try_from(members.len())
            .expect("member count fits a u32")
            .to_le_bytes(),
    );
    for (reference, ordinal) in members {
        push_reference_u64(&mut out, u64::from(*reference));
        out.extend_from_slice(&ordinal.to_le_bytes());
    }
    out.extend_from_slice(body);
    push_reference_u64(&mut out, u64::from(owner));
    out.extend_from_slice(&mask.to_le_bytes());
    out.extend_from_slice(
        &u32::try_from(returns.len())
            .expect("return count fits a u32")
            .to_le_bytes(),
    );
    for reference in returns {
        push_reference_u64(&mut out, u64::from(*reference));
    }
    out
}

/// A relation record: a paired member run, an empty property block,
/// `class_members`, and the trailing zero byte. The record ends where the
/// parse must end.
fn relation_record(
    members: &[(u32, u32)],
    class_members: &[u8],
    owner: u32,
    mask: u64,
    returns: &[u32],
) -> Vec<u8> {
    let body = [&[0], class_members].concat();
    let mut out = relation_frame(members, &body, owner, mask, returns);
    out.push(0);
    out
}

/// The two pattern tables, both empty.
fn empty_pattern_tables() -> [u8; 8] {
    [0u8; 8]
}

/// One rectangular direction clause.
fn push_direction_clause(
    out: &mut Vec<u8>,
    count: u32,
    count_parameter: u32,
    direction: [f64; 3],
    distance: f64,
    distance_parameter: u32,
) {
    out.extend_from_slice(&count.to_le_bytes());
    push_reference_u64(out, u64::from(count_parameter));
    for axis in direction {
        out.extend_from_slice(&axis.to_le_bytes());
    }
    out.extend_from_slice(&distance.to_le_bytes());
    push_reference_u64(out, u64::from(distance_parameter));
}

/// A glyph run: the text reference, the character count, and one block of
/// `u32 16` and a row-major 4x4 transform.
fn push_glyph_run(out: &mut Vec<u8>, text: u32, translation: f64) {
    push_reference_u64(out, u64::from(text));
    out.extend_from_slice(&1u32.to_le_bytes());
    out.extend_from_slice(&16u32.to_le_bytes());
    for row in 0..4 {
        for column in 0..4 {
            let value = if row == 0 && column == 3 {
                translation
            } else {
                f64::from(u8::from(row == column))
            };
            out.extend_from_slice(&value.to_le_bytes());
        }
    }
}

#[test]
fn relation_classes_are_named_by_type_guid() {
    assert_eq!(
        SketchRelationClass::of("60403D47-0C49-49B0-BDE8-1679608164A2", 3),
        Some(SketchRelationClass::Plain)
    );
    assert_eq!(
        SketchRelationClass::of("d3bd153b-eb8a-405e-9d29-69ee0c3d227c", 0),
        Some(SketchRelationClass::Plain)
    );
    assert_eq!(
        SketchRelationClass::of("73762C3B-82DC-4632-93B0-B8FE1CC5282F", 0),
        Some(SketchRelationClass::Plain)
    );
    assert_eq!(
        SketchRelationClass::of("24DB790E-3DCD-4336-AFA3-6F119EF2239B", 0),
        Some(SketchRelationClass::Tangent)
    );
    assert_eq!(
        SketchRelationClass::of("8269E861-0BB7-47E0-9911-5AE3EC475058", 3),
        Some(SketchRelationClass::CircularPattern)
    );
    assert_eq!(
        SketchRelationClass::of("40800FB9-C2BE-494E-A047-7D76E82B9F6C", 5),
        Some(SketchRelationClass::RectangularPattern)
    );
    assert_eq!(
        SketchRelationClass::of("8B369926-123F-4F9D-878E-6D4C076128D3", 0),
        Some(SketchRelationClass::TextFrame)
    );
    assert_eq!(
        SketchRelationClass::of("9D30FCDC-EA07-4141-93E2-918B1A59E962", 0),
        Some(SketchRelationClass::TextPath {
            leading_flag: false
        })
    );
    assert_eq!(
        SketchRelationClass::of("9D30FCDC-EA07-4141-93E2-918B1A59E962", 1),
        Some(SketchRelationClass::TextPath { leading_flag: true })
    );
    assert_eq!(
        SketchRelationClass::of("69EE2FA7-BCC7-449E-9CA9-976CEFDFED44", 0),
        None
    );
}

#[test]
fn rectangular_pattern_withholds_an_invalid_count_beside_a_null_parameter() {
    let mut class_members = vec![0, 0, 0];
    class_members.extend_from_slice(&2u32.to_le_bytes());
    // The first counted-run reference uses the segment form. Its trailing
    // segment value is a plausible count if a reader starts one reference
    // early.
    class_members.push(1);
    class_members.extend_from_slice(&900u64.to_le_bytes());
    class_members.extend_from_slice(&[0, 1]);
    class_members.extend_from_slice(&2u32.to_le_bytes());
    push_reference_u64(&mut class_members, 901);
    class_members.extend_from_slice(&empty_pattern_tables());

    class_members.extend_from_slice(&0u32.to_le_bytes());
    push_absent_reference(&mut class_members);
    // Together with the empty table counts and absent-reference marker,
    // these bytes form a shifted unit vector `[0, 1, 0]`.
    class_members.extend_from_slice(&[0x00, 0xf0, 0x3f, 0, 0, 0, 0, 0]);
    class_members.extend_from_slice(&0.0f64.to_le_bytes());
    class_members.extend_from_slice(&0.0f64.to_le_bytes());
    class_members.extend_from_slice(&0.0f64.to_le_bytes());
    push_reference_u64(&mut class_members, 470);

    push_direction_clause(&mut class_members, 1, 467, [1.0, 0.0, 0.0], 0.5, 473);
    let record = relation_record(&[(300, 1)], &class_members, 201, 0x2000_0000, &[300]);
    let mut parsed =
        tested_parse_classed_sketch_relation(&record, SketchRelationClass::RectangularPattern)
            .expect("the classed parse retains the incomplete relation");

    assert_eq!(
        parsed
            .auxiliary_references
            .iter()
            .map(|row| row.value)
            .collect::<Vec<_>>(),
        [900, 901, 470, 467, 473]
    );
    assert!(matches!(
        parsed.class_members,
        super::super::RelationClassMembers::Rectangular {
            reference_count: 2,
            ..
        }
    ));
    assert!(matches!(
        parsed.class_members,
        super::super::RelationClassMembers::Rectangular { clauses, .. } if clauses[0].count_parameter.is_none()
    ));
    assert_eq!(decode_pattern_definition(&record, &mut parsed), None);
}

#[test]
fn text_path_relation_reads_its_glyph_run_at_both_versions() {
    for leading_flag in [false, true] {
        let mut class_members = Vec::new();
        if leading_flag {
            class_members.push(1);
        }
        push_glyph_run(&mut class_members, 2, 5.0);
        let record = relation_record(
            &[(1, 1), (2, 0)],
            &class_members,
            201,
            0x200_0000_0000,
            &[1],
        );
        let mut parsed = tested_parse_classed_sketch_relation(
            &record,
            SketchRelationClass::TextPath { leading_flag },
        )
        .expect("the classed parse reads the record");
        assert_eq!(
            parsed
                .auxiliary_references
                .iter()
                .map(|row| row.value)
                .collect::<Vec<_>>(),
            [2]
        );
        assert_eq!(parsed.parsed_end, record.len());
        let Some(SketchPatternDefinition::TextPath {
            text_reference,
            glyph_transforms,
        }) = decode_pattern_definition(&record, &mut parsed)
        else {
            panic!("expected a text-path pattern definition");
        };
        assert_eq!(text_reference, 2);
        assert_eq!(glyph_transforms[0].rows()[0][3], 5.0);
        // The version-0 layout has no leading byte, so reading one steps
        // into the text reference and the run no longer closes.
        assert!(tested_parse_classed_sketch_relation(
            &record,
            SketchRelationClass::TextPath {
                leading_flag: !leading_flag
            }
        )
        .is_none_or(|other| other.parsed_end != record.len()));
    }
}

#[test]
fn text_path_glyph_constructor_rejects_non_finite_source_coefficients() {
    for translation in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let mut class_members = Vec::new();
        push_glyph_run(&mut class_members, 2, translation);
        let record = relation_record(
            &[(1, 1), (2, 0)],
            &class_members,
            201,
            0x200_0000_0000,
            &[1],
        );
        assert!(tested_parse_classed_sketch_relation(
            &record,
            SketchRelationClass::TextPath {
                leading_flag: false
            }
        )
        .is_none());
    }
}

#[test]
fn fixture_relation_frames_retain_source_bytes_and_rectangular_flags() {
    let cases = crate::test_support::sketch_relations::relation_fixture_records();
    for case in cases {
        let relation = case.decode();
        assert_eq!(
            relation.raw_bytes(),
            case.source_hex.as_ref(),
            "{}",
            case.label
        );
        assert_eq!(
            rectangular_pattern_flags(relation.raw_bytes()),
            case.rectangular_flags,
            "{}",
            case.label
        );
        let json = json::to_string(&relation).unwrap();
        let restored: crate::records::sketch_relations::SketchRelation =
            serde_json::from_str(&json).unwrap();
        assert_eq!(restored, relation, "{}", case.label);
    }
}

#[test]
fn text_frame_center_does_not_substitute_for_an_absent_text_reference() {
    let mut class_members = Vec::new();
    push_reference_u64(&mut class_members, 2394);
    push_absent_reference(&mut class_members);
    let record = relation_record(
        &[(2394, 0), (2403, 0)],
        &class_members,
        201,
        0x100_0000_0000,
        &[2403],
    );
    let mut parsed =
        tested_parse_classed_sketch_relation(&record, SketchRelationClass::TextFrame).unwrap();
    assert_eq!(decode_pattern_definition(&record, &mut parsed), None);
}
