// SPDX-License-Identifier: Apache-2.0
//! Tests for the opt-in ISO 10303-26 Part 26 HDF5 adapter.

use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, Confidence, DecodeOptions};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::examples::unit_cube;
use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::products::{Occurrence, ProductDefinition, ProductDefinitionKind, Storage};
use cadmpeg_ir::transform::Transform;

use super::{
    decode_part26_hdf5, encode_entity_row, encode_ohdr_v2, jenkins_lookup3, msg_attr_string,
    msg_attr_u32, msg_attr_u64, msg_dataset_opaque_u8_1d, msg_link_hard, write_part26_hdf5,
    write_population_hdf5, Part26Hdf5Error, Part26Hdf5Limits, Part26Hdf5Profile, HDF5_SIGNATURE,
    PART26_ED1_EDITION, UNDEF_ADDR,
};
use crate::dialect::StepSchema;
use crate::express_population::{
    Population, PopulationHeader, PopulationPartial, PopulationRecord, PopulationValue,
};
use crate::options::StepWriteOptions;
use crate::StepCodec;

fn translate(x: f64, y: f64, z: f64) -> Transform {
    Transform::affine([[1.0, 0.0, 0.0, x], [0.0, 1.0, 0.0, y], [0.0, 0.0, 1.0, z]])
        .expect("translation transform")
}

/// Builds a two-occurrence AP242 assembly matching the Part 28 XML test fixture.
fn two_occurrence_assembly_ir() -> CadIr {
    let mut ir = unit_cube().expect("unit cube");
    let part_id =
        ProductDefinitionId::mint("test:part26:product-definition#cube").expect("part id");
    let asm_id = ProductDefinitionId::mint("test:part26:product-definition#asm").expect("asm id");
    let occ1_id = OccurrenceId::mint("test:part26:occurrence#occ-1").expect("occ 1");
    let occ2_id = OccurrenceId::mint("test:part26:occurrence#occ-2").expect("occ 2");

    let mut part_def = ProductDefinition::new(part_id.clone(), Storage::Embedded);
    part_def.kind = Some(ProductDefinitionKind::Part);
    part_def.source_name = Some("CubePart".to_owned());
    part_def.label = Some("CubePart".to_owned());
    for body in &ir.geometry.bodies {
        part_def.bodies.push(body.id.clone());
    }

    let mut asm_def = ProductDefinition::new(asm_id, Storage::Embedded);
    asm_def.kind = Some(ProductDefinitionKind::Assembly);
    asm_def.source_name = Some("TwoOccAssembly".to_owned());
    asm_def.label = Some("TwoOccAssembly".to_owned());
    asm_def.occurrences.push(occ1_id.clone());
    asm_def.occurrences.push(occ2_id.clone());

    let t1 = Transform::identity();
    let t2 = translate(10.0, 20.0, 30.0);

    ir.model.product_definitions = vec![part_def, asm_def];
    ir.model.occurrences = vec![
        Occurrence::new(occ1_id, part_id.clone(), Some(t1)),
        Occurrence::new(occ2_id, part_id, Some(t2)),
    ];
    ir.finalize();
    ir
}

fn assembly_summary(ir: &CadIr) -> (usize, usize, Vec<[f64; 3]>) {
    let mut translations: Vec<[f64; 3]> = ir
        .model
        .occurrences
        .iter()
        .filter_map(|occ| occ.transform)
        .map(|t| {
            let rows = t.affine_rows();
            [rows[0][3], rows[1][3], rows[2][3]]
        })
        .collect();
    translations.sort_by(|a, b| {
        a[0].total_cmp(&b[0])
            .then_with(|| a[1].total_cmp(&b[1]))
            .then_with(|| a[2].total_cmp(&b[2]))
    });
    (
        ir.model.product_definitions.len(),
        ir.model.occurrences.len(),
        translations,
    )
}

fn assert_vec3_eq(actual: [f64; 3], expected: [f64; 3], label: &str) {
    for i in 0..3 {
        assert!(
            (actual[i] - expected[i]).abs() < 1e-9,
            "{label}[{i}]: actual {} != expected {}",
            actual[i],
            expected[i]
        );
    }
}

/// Helper to build a minimal custom HDF5 population with exact raw dataset bytes
/// so tests can inject corrupted handles or mismatched `set_unset_bitmap` bits.
fn build_single_dataset_hdf5(
    profile: &Part26Hdf5Profile,
    table_name: &str,
    row_bytes: &[u8],
    row_count: u64,
    schema_override: Option<&str>,
    edition_override: Option<&str>,
) -> Vec<u8> {
    let schema_id = schema_override.unwrap_or(&profile.schema_identifier);
    let edition = edition_override.unwrap_or(&profile.mapping_edition);
    let mut file = vec![0u8; 48];
    let raw_addr = u64::try_from(file.len()).expect("raw addr");
    file.extend_from_slice(row_bytes);

    let mut ds_msgs =
        msg_dataset_opaque_u8_1d(u64::try_from(row_bytes.len()).expect("row len"), raw_addr);
    ds_msgs.push(msg_attr_string("entity_name", table_name).unwrap());
    ds_msgs.push(msg_attr_u64("instance_count", row_count).unwrap());
    ds_msgs.push(msg_attr_u32("dataset_index", 0).unwrap());
    ds_msgs.push(msg_attr_u32("format_version", 1).unwrap());
    let ds_ohdr = encode_ohdr_v2(&ds_msgs).unwrap();
    let ds_addr = u64::try_from(file.len()).expect("ds addr");
    file.extend_from_slice(&ds_ohdr);

    let obj_ohdr =
        encode_ohdr_v2(&[msg_link_hard(&format!("{table_name}_instances"), ds_addr).unwrap()])
            .unwrap();
    let obj_addr = u64::try_from(file.len()).expect("obj addr");
    file.extend_from_slice(&obj_ohdr);

    let pop_msgs = vec![
        msg_attr_string("iso_10303-26_data", schema_id).unwrap(),
        msg_attr_string("iso_10303_26_mapping_edition", edition).unwrap(),
        msg_attr_string("iso_10303_26_data_set_names", table_name).unwrap(),
        msg_link_hard(&format!("{table_name}_objects"), obj_addr).unwrap(),
    ];
    let pop_ohdr = encode_ohdr_v2(&pop_msgs).unwrap();
    let pop_addr = u64::try_from(file.len()).expect("pop addr");
    file.extend_from_slice(&pop_ohdr);

    let schema_msgs = vec![
        msg_attr_string("iso_10303_26_schema", schema_id).unwrap(),
        msg_attr_string("iso_10303_26_mapping_edition", edition).unwrap(),
    ];
    let schema_ohdr = encode_ohdr_v2(&schema_msgs).unwrap();
    let schema_addr = u64::try_from(file.len()).expect("schema addr");
    file.extend_from_slice(&schema_ohdr);

    let root_ohdr = encode_ohdr_v2(&[
        msg_link_hard(&profile.schema_group_name(), schema_addr).unwrap(),
        msg_link_hard("population", pop_addr).unwrap(),
    ])
    .unwrap();
    let root_addr = u64::try_from(file.len()).expect("root addr");
    file.extend_from_slice(&root_ohdr);

    let eof_addr = u64::try_from(file.len()).expect("eof addr");
    file[0..8].copy_from_slice(HDF5_SIGNATURE);
    file[8] = 2;
    file[9] = 8;
    file[10] = 8;
    file[11] = 0;
    file[12..20].copy_from_slice(&0_u64.to_le_bytes());
    file[20..28].copy_from_slice(&UNDEF_ADDR.to_le_bytes());
    file[28..36].copy_from_slice(&eof_addr.to_le_bytes());
    file[36..44].copy_from_slice(&root_addr.to_le_bytes());
    let csum = jenkins_lookup3(&file[0..44]);
    file[44..48].copy_from_slice(&csum.to_le_bytes());
    file
}

#[test]
fn hdf5_output_has_valid_signature_and_is_refused_by_default_codec() {
    let profile = Part26Hdf5Profile::ap242_ed3();
    let ir = two_occurrence_assembly_ir();
    let bytes = write_part26_hdf5(&ir, &profile, &StepWriteOptions::default()).expect("write h5");
    assert!(bytes.starts_with(b"\x89HDF\r\n\x1a\n"));

    let codec = StepCodec::default();
    assert_eq!(
        cadmpeg_test_support::detection::confidence(&codec, &bytes),
        Confidence::Medium
    );
    let err = codec
        .decode(&mut Cursor::new(&bytes), &DecodeOptions::default())
        .expect_err("default codec must refuse Part 26 HDF5");
    assert!(matches!(
        err,
        cadmpeg_ir::DecodeFailure::Codec(cadmpeg_core::CodecError::UnsupportedDialect { .. })
    ));

    // Confirm an independent HDF5 reader parses our superblock and groups.
    let parsed = hdf5_reader::Hdf5File::from_bytes(&bytes).expect("independent HDF5 read");
    let root = parsed.root_group().expect("root group");
    let (groups, _datasets) = root.member_names().expect("root member names");
    assert!(
        groups.iter().any(|n| n == &profile.schema_group_name()),
        "missing schema group in {groups:?}"
    );
    assert!(
        groups.iter().any(|n| n == "population"),
        "missing population group in {groups:?}"
    );
}

#[test]
fn two_occurrence_assembly_matches_part21_and_round_trips_5mm_move() {
    let profile = Part26Hdf5Profile::ap242_ed3();
    let opts = StepWriteOptions::default();
    let base_ir = two_occurrence_assembly_ir();

    let mut p21_bytes = Vec::new();
    crate::export::write_step(&base_ir, &mut p21_bytes, StepSchema::Ap242Edition3, &opts)
        .expect("export matched Part 21");
    let p21_ir = StepCodec::default()
        .decode(&mut Cursor::new(&p21_bytes), &DecodeOptions::default())
        .expect("decode matched Part 21")
        .ir()
        .clone();
    crate::test_support::assert_valid(&p21_ir);

    let h5_bytes = write_part26_hdf5(&base_ir, &profile, &opts).expect("write Part 26 HDF5");
    let h5_ir = decode_part26_hdf5(&h5_bytes, &profile, &Part26Hdf5Limits::default())
        .expect("decode Part 26 HDF5");
    crate::test_support::assert_valid(&h5_ir);

    let source = h5_ir.source.as_ref().expect("source meta");
    assert_eq!(
        source
            .attributes
            .get("part26_mapping_edition")
            .map(String::as_str),
        Some(PART26_ED1_EDITION)
    );
    assert_eq!(
        source.attributes.get("part26_profile").map(String::as_str),
        Some(profile.profile_id.as_str())
    );
    assert_eq!(
        source
            .dialects()
            .expect("dialects")
            .primary()
            .dialect()
            .as_str(),
        "step:part26-hdf5"
    );

    let (p21_defs, p21_occs, p21_t) = assembly_summary(&p21_ir);
    let (h5_defs, h5_occs, h5_t) = assembly_summary(&h5_ir);
    assert_eq!(h5_defs, p21_defs);
    assert_eq!(h5_occs, p21_occs);
    assert_eq!(h5_t.len(), p21_t.len());
    for (idx, (actual, expected)) in h5_t.iter().zip(&p21_t).enumerate() {
        assert_vec3_eq(*actual, *expected, &format!("occ[{idx}]"));
    }
    assert_eq!(h5_ir.geometry.bodies.len(), p21_ir.geometry.bodies.len());
    assert_eq!(h5_ir.geometry.faces.len(), p21_ir.geometry.faces.len());

    // Move second occurrence by +5 mm in X, write back in Part 26 HDF5, re-read.
    let mut moved = h5_ir.clone();
    let mut found = false;
    for occ in &mut moved.model.occurrences {
        if let Some(t) = occ.transform {
            let rows = t.affine_rows();
            if (rows[0][3] - 10.0).abs() < 1e-6 {
                occ.transform = Some(translate(rows[0][3] + 5.0, rows[1][3], rows[2][3]));
                found = true;
                break;
            }
        }
    }
    assert!(found, "expected second occurrence at x=10");

    let rewritten = write_part26_hdf5(&moved, &profile, &opts).expect("rewrite moved h5");
    let reread = decode_part26_hdf5(&rewritten, &profile, &Part26Hdf5Limits::default())
        .expect("re-read moved h5");
    crate::test_support::assert_valid(&reread);

    let (_, _, reread_t) = assembly_summary(&reread);
    assert!(
        reread_t.iter().any(|v| (v[0] - 0.0).abs() < 1e-9
            && (v[1] - 0.0).abs() < 1e-9
            && (v[2] - 0.0).abs() < 1e-9),
        "first occurrence must stay at origin: {reread_t:?}"
    );
    assert!(
        reread_t.iter().any(|v| (v[0] - 15.0).abs() < 1e-9
            && (v[1] - 20.0).abs() < 1e-9
            && (v[2] - 30.0).abs() < 1e-9),
        "second occurrence must move by +5 mm to (15, 20, 30): {reread_t:?}"
    );
}

#[test]
fn validates_missing_handle_optional_bitmap_and_ordered_aggregates() {
    let profile = Part26Hdf5Profile::ap242_ed3();
    let limits = Part26Hdf5Limits::default();

    // Missing reference handle target: dataset=9, instance=42.
    let mut bad_handle_row = Vec::new();
    bad_handle_row.extend_from_slice(&1_u64.to_le_bytes()); // entity_id
    bad_handle_row.extend_from_slice(&1_u32.to_le_bytes()); // partial_count
    let name = b"AXIS2_PLACEMENT_3D";
    let name_len_u32 = u32::try_from(name.len()).expect("name len");
    bad_handle_row.extend_from_slice(&name_len_u32.to_le_bytes());
    bad_handle_row.extend_from_slice(name);
    bad_handle_row.extend_from_slice(&1_u32.to_le_bytes()); // arg_count
    bad_handle_row.push(0x01); // bitmap: arg 0 present
    bad_handle_row.push(0x07); // TAG_INSTANCE_REF_HANDLE
    bad_handle_row.extend_from_slice(&9_u32.to_le_bytes());
    bad_handle_row.extend_from_slice(&42_u32.to_le_bytes());
    let h5_bad_ref = build_single_dataset_hdf5(
        &profile,
        "AXIS2_PLACEMENT_3D",
        &bad_handle_row,
        1,
        None,
        None,
    );
    assert_eq!(
        decode_part26_hdf5(&h5_bad_ref, &profile, &limits).unwrap_err(),
        Part26Hdf5Error::MissingReferenceTarget {
            from_id: 1,
            dataset_index: 9,
            instance_index: 42,
        }
    );

    // Mismatched set_unset_bitmap: bit=1 (present) while value is TAG_OMITTED (0x00).
    let mut bad_bitmap_row = Vec::new();
    bad_bitmap_row.extend_from_slice(&2_u64.to_le_bytes());
    bad_bitmap_row.extend_from_slice(&1_u32.to_le_bytes());
    bad_bitmap_row.extend_from_slice(&name_len_u32.to_le_bytes());
    bad_bitmap_row.extend_from_slice(name);
    bad_bitmap_row.extend_from_slice(&1_u32.to_le_bytes());
    bad_bitmap_row.push(0x01); // claims present!
    bad_bitmap_row.push(0x00); // TAG_OMITTED!
    let h5_bad_bmp = build_single_dataset_hdf5(
        &profile,
        "AXIS2_PLACEMENT_3D",
        &bad_bitmap_row,
        1,
        None,
        None,
    );
    assert!(matches!(
        decode_part26_hdf5(&h5_bad_bmp, &profile, &limits).unwrap_err(),
        Part26Hdf5Error::InvalidOptionalBitmap {
            entity_id: 2,
            arg_index: 0,
            ..
        }
    ));

    // Verify ordered aggregates preserve exact coordinate ordering through write+read.
    let pop = Population {
        header: PopulationHeader::for_schema(profile.schema_identifier.clone()),
        records: vec![PopulationRecord {
            id: 10,
            partials: vec![PopulationPartial {
                name: "CARTESIAN_POINT".to_owned(),
                args: vec![
                    PopulationValue::String("pt".to_owned()),
                    PopulationValue::List(vec![
                        PopulationValue::Real(1.25),
                        PopulationValue::Real(-2.5),
                        PopulationValue::Real(3.75),
                    ]),
                ],
            }],
        }],
    };
    let h5 = write_population_hdf5(&pop, &profile).expect("write population");
    let decoded = super::read_population_hdf5(&h5, &profile, &limits).expect("read population");
    assert_eq!(
        decoded.records[0].partials[0].args[1],
        PopulationValue::List(vec![
            PopulationValue::Real(1.25),
            PopulationValue::Real(-2.5),
            PopulationValue::Real(3.75),
        ])
    );
}

#[test]
fn rejects_mismatched_schema_edition_checksum_and_resource_limits() {
    let profile = Part26Hdf5Profile::ap242_ed3();
    let limits = Part26Hdf5Limits::default();

    let h5_wrong_schema = build_single_dataset_hdf5(
        &profile,
        "CARTESIAN_POINT",
        &[],
        0,
        Some("CONFIG_CONTROL_DESIGN"),
        None,
    );
    assert!(matches!(
        decode_part26_hdf5(&h5_wrong_schema, &profile, &limits).unwrap_err(),
        Part26Hdf5Error::SchemaMismatch { .. }
    ));

    let h5_wrong_edition = build_single_dataset_hdf5(
        &profile,
        "CARTESIAN_POINT",
        &[],
        0,
        None,
        Some("ISO/TS 10303-26:2011 ed-9"),
    );
    assert!(matches!(
        decode_part26_hdf5(&h5_wrong_edition, &profile, &limits).unwrap_err(),
        Part26Hdf5Error::MappingEditionMismatch { .. }
    ));

    let mut corrupted = build_single_dataset_hdf5(&profile, "CARTESIAN_POINT", &[], 0, None, None);
    corrupted[10] ^= 0xFF;
    assert!(matches!(
        decode_part26_hdf5(&corrupted, &profile, &limits).unwrap_err(),
        Part26Hdf5Error::MalformedContainer { .. } | Part26Hdf5Error::InvalidChecksum { .. }
    ));

    let mut bad_csum = build_single_dataset_hdf5(&profile, "CARTESIAN_POINT", &[], 0, None, None);
    bad_csum[44] ^= 0x01;
    assert!(matches!(
        decode_part26_hdf5(&bad_csum, &profile, &limits).unwrap_err(),
        Part26Hdf5Error::InvalidChecksum { .. }
    ));

    // Duplicate Entity-Instance-Identifier check.
    let rec = PopulationRecord {
        id: 7,
        partials: vec![PopulationPartial {
            name: "CARTESIAN_POINT".to_owned(),
            args: vec![PopulationValue::Omitted],
        }],
    };
    let mut dup_rows = Vec::new();
    encode_entity_row(&mut dup_rows, &rec, &std::collections::BTreeMap::default()).unwrap();
    encode_entity_row(&mut dup_rows, &rec, &std::collections::BTreeMap::default()).unwrap();
    let h5_dup = build_single_dataset_hdf5(&profile, "CARTESIAN_POINT", &dup_rows, 2, None, None);
    assert_eq!(
        decode_part26_hdf5(&h5_dup, &profile, &limits).unwrap_err(),
        Part26Hdf5Error::DuplicateEntityId { id: 7 }
    );

    // Resource limits.
    let ir = two_occurrence_assembly_ir();
    let real_h5 = write_part26_hdf5(&ir, &profile, &StepWriteOptions::default()).unwrap();
    assert!(matches!(
        decode_part26_hdf5(
            &real_h5,
            &profile,
            &Part26Hdf5Limits {
                max_bytes: 16,
                ..Default::default()
            }
        )
        .unwrap_err(),
        Part26Hdf5Error::ByteLimitExceeded { .. }
    ));
    assert!(matches!(
        decode_part26_hdf5(
            &real_h5,
            &profile,
            &Part26Hdf5Limits {
                max_datasets: 1,
                ..Default::default()
            }
        )
        .unwrap_err(),
        Part26Hdf5Error::DatasetLimitExceeded { .. }
    ));
    assert!(matches!(
        decode_part26_hdf5(
            &real_h5,
            &profile,
            &Part26Hdf5Limits {
                max_instances: 1,
                ..Default::default()
            }
        )
        .unwrap_err(),
        Part26Hdf5Error::InstanceLimitExceeded { .. }
    ));
    assert!(matches!(
        decode_part26_hdf5(
            &real_h5,
            &profile,
            &Part26Hdf5Limits {
                max_aggregate_len: 1,
                ..Default::default()
            }
        )
        .unwrap_err(),
        Part26Hdf5Error::AggregateLimitExceeded { .. }
    ));
    assert!(matches!(
        decode_part26_hdf5(
            &real_h5,
            &profile,
            &Part26Hdf5Limits {
                max_ref_depth: 1,
                ..Default::default()
            }
        )
        .unwrap_err(),
        Part26Hdf5Error::ReferenceDepthExceeded { .. }
    ));
    assert!(matches!(
        Part26Hdf5Profile::for_ap242_edition(StepSchema::Ap203Edition1).unwrap_err(),
        Part26Hdf5Error::UnsupportedProfile { .. }
    ));
    assert_eq!(
        decode_part26_hdf5(b"not hdf5", &profile, &limits).unwrap_err(),
        Part26Hdf5Error::InvalidSignature
    );
}

#[test]
fn rejects_bogus_declared_counts_and_truncated_containers() {
    let profile = Part26Hdf5Profile::ap242_ed3();
    let limits = Part26Hdf5Limits::default();

    // Bogus partial count larger than remaining dataset bytes.
    let mut bogus_partials = Vec::new();
    bogus_partials.extend_from_slice(&1_u64.to_le_bytes()); // entity_id
    bogus_partials.extend_from_slice(&9_999_u32.to_le_bytes()); // partial_count
    let h5_partials =
        build_single_dataset_hdf5(&profile, "CARTESIAN_POINT", &bogus_partials, 1, None, None);
    assert!(matches!(
        decode_part26_hdf5(&h5_partials, &profile, &limits).unwrap_err(),
        Part26Hdf5Error::InvalidValue { entity_id: 1, .. }
    ));

    // Bogus arg count larger than remaining dataset bytes after bitmap.
    let mut bogus_args = Vec::new();
    bogus_args.extend_from_slice(&2_u64.to_le_bytes()); // entity_id
    bogus_args.extend_from_slice(&1_u32.to_le_bytes()); // partial_count
    let name = b"CARTESIAN_POINT";
    bogus_args.extend_from_slice(&u32::try_from(name.len()).unwrap().to_le_bytes());
    bogus_args.extend_from_slice(name);
    bogus_args.extend_from_slice(&512_u32.to_le_bytes()); // arg_count
    bogus_args.extend_from_slice(&[0_u8; 64]); // bitmap only, no arg tags
    let h5_args =
        build_single_dataset_hdf5(&profile, "CARTESIAN_POINT", &bogus_args, 1, None, None);
    assert!(matches!(
        decode_part26_hdf5(&h5_args, &profile, &limits).unwrap_err(),
        Part26Hdf5Error::InvalidValue { entity_id: 2, .. }
    ));

    // Bogus TAG_LIST length larger than remaining dataset bytes.
    let mut bogus_list = Vec::new();
    bogus_list.extend_from_slice(&3_u64.to_le_bytes()); // entity_id
    bogus_list.extend_from_slice(&1_u32.to_le_bytes()); // partial_count
    bogus_list.extend_from_slice(&u32::try_from(name.len()).unwrap().to_le_bytes());
    bogus_list.extend_from_slice(name);
    bogus_list.extend_from_slice(&1_u32.to_le_bytes()); // arg_count
    bogus_list.push(0x01); // bitmap: arg 0 present
    bogus_list.push(super::TAG_LIST);
    bogus_list.extend_from_slice(&9_999_u32.to_le_bytes()); // list count
    let h5_list =
        build_single_dataset_hdf5(&profile, "CARTESIAN_POINT", &bogus_list, 1, None, None);
    assert!(matches!(
        decode_part26_hdf5(&h5_list, &profile, &limits).unwrap_err(),
        Part26Hdf5Error::InvalidValue { entity_id: 3, .. }
    ));

    // Truncated prefixes of a valid HDF5 container never panic.
    let valid = write_part26_hdf5(
        &two_occurrence_assembly_ir(),
        &profile,
        &StepWriteOptions::default(),
    )
    .expect("write h5");
    for prefix_len in [0, 1, 8, 9, 10, 43, 47, 48, valid.len() / 2, valid.len() - 1] {
        let err = decode_part26_hdf5(&valid[..prefix_len], &profile, &limits)
            .expect_err("truncated container must fail");
        assert!(
            matches!(
                err,
                Part26Hdf5Error::InvalidSignature
                    | Part26Hdf5Error::MalformedContainer { .. }
                    | Part26Hdf5Error::InvalidChecksum { .. }
            ),
            "prefix_len={prefix_len}: unexpected error {err:?}"
        );
    }
}
