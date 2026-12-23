// SPDX-License-Identifier: Apache-2.0
//! Legacy-entity tests over synthetic CATPart streams.

#![allow(clippy::doc_markdown)]

use crate::legacy_entity::design_records::{FieldValue, Scalar};
use crate::legacy_entity::LegacyEntityRun;
use crate::legacy_entity::RunStreams;
use crate::legacy_entity::CATALOG_OPEN;
use crate::legacy_entity::SCHEMA_PROGRAM_FOOTER;
use crate::legacy_entity::SCHEMA_PROGRAM_FOOTER_BODY;
use crate::legacy_entity::SCHEMA_PROGRAM_PREFIX;

mod identity;
mod restated;
mod transfer;

use crate::container;
use crate::test_support::test_container::fragmented_catpart;
use crate::test_support::test_legacy_run::{parse_runs, Run};

fn identity(bytes: &mut Vec<u8>, entity_id: u32) {
    identity_with_lead(bytes, entity_id, 0x81);
}

fn identity_with_lead(bytes: &mut Vec<u8>, entity_id: u32, lead: u8) {
    bytes.push(0xea);
    bytes.extend_from_slice(&entity_id.to_le_bytes());
    bytes.push(lead);
    bytes.extend_from_slice(&[0xfd, 0x8c]);
}

#[test]
fn retains_a_schema_program_closed_by_the_first_complete_footer() {
    let mut bytes = Vec::new();
    identity(&mut bytes, 1);
    bytes.extend_from_slice(CATALOG_OPEN);
    bytes.extend_from_slice(SCHEMA_PROGRAM_PREFIX);
    let program_offset = bytes.len();
    bytes.extend_from_slice(&[0x81, 0x04, b'F', b'o', b'o', 0x84, 0xfe]);
    let footer_offset = bytes.len();
    bytes.extend_from_slice(SCHEMA_PROGRAM_FOOTER);

    let runs = parse_runs(&bytes);
    let program = runs[0]
        .schema_program
        .as_ref()
        .expect("complete schema program");
    assert_eq!(program.offset, program_offset);
    assert_eq!(program.boundary_offset, footer_offset);
    assert_eq!(
        program.boundary,
        super::LegacySchemaProgramBoundary::VendorFooter
    );
    assert_eq!(program.bytes, [0x81, 0x04, b'F', b'o', b'o', 0x84, 0xfe]);
    assert_eq!(
        program.identifiers,
        [super::LegacySchemaIdentifier {
            offset: program_offset + 1,
            value: "Foo".to_string(),
        }]
    );

    let mut unterminated = bytes.clone();
    unterminated[footer_offset - 1] = 0x81;
    assert!(parse_runs(&unterminated)[0].schema_program.is_none());

    let mut repeated_footer = bytes.clone();
    repeated_footer.splice(
        footer_offset..footer_offset,
        SCHEMA_PROGRAM_FOOTER.iter().copied(),
    );
    let repeated_runs = parse_runs(&repeated_footer);
    let repeated = repeated_runs[0]
        .schema_program
        .as_ref()
        .expect("first complete footer closes the program");
    assert_eq!(repeated.boundary_offset, footer_offset);

    let mut incomplete_footer = bytes;
    let incomplete_footer_offset = program_offset + 1;
    incomplete_footer.splice(
        incomplete_footer_offset..incomplete_footer_offset,
        SCHEMA_PROGRAM_FOOTER.iter().copied(),
    );
    let incomplete_runs = parse_runs(&incomplete_footer);
    let program = incomplete_runs[0]
        .schema_program
        .as_ref()
        .expect("incomplete footer does not shadow a complete footer");
    assert_eq!(
        program.boundary_offset,
        footer_offset + SCHEMA_PROGRAM_FOOTER.len()
    );
}

fn directory_bound_runs(bytes: &[u8], directory_offset: usize) -> Vec<LegacyEntityRun> {
    RunStreams {
        directory_offset: Some(directory_offset),
        ..RunStreams::of(bytes)
    }
    .runs()
    .into_iter()
    .map(|stored| stored.run)
    .collect()
}

#[test]
fn retains_a_schema_program_closed_by_the_outer_directory() {
    let mut bytes = Vec::new();
    identity(&mut bytes, 1);
    bytes.extend_from_slice(CATALOG_OPEN);
    bytes.extend_from_slice(SCHEMA_PROGRAM_PREFIX);
    let program_offset = bytes.len();
    bytes.extend_from_slice(&[0x81, 0x04, b'F', b'o', b'o', 0x84, 0xfe]);
    let directory_offset = bytes.len();
    bytes.extend_from_slice(container::DIR_MAGIC);

    let runs = directory_bound_runs(&bytes, directory_offset);
    let program = runs[0]
        .schema_program
        .as_ref()
        .expect("directory-bound schema program");
    assert_eq!(program.offset, program_offset);
    assert_eq!(program.boundary_offset, directory_offset);
    assert_eq!(
        program.boundary,
        super::LegacySchemaProgramBoundary::StreamDirectory
    );
    assert_eq!(program.bytes, [0x81, 0x04, b'F', b'o', b'o', 0x84, 0xfe]);

    let mut unterminated = bytes;
    unterminated[directory_offset - 1] = 0x81;
    assert!(directory_bound_runs(&unterminated, directory_offset)[0]
        .schema_program
        .is_none());
}

#[test]
fn drops_an_identity_that_starts_inside_the_preceding_production() {
    let mut bytes = Vec::new();
    identity(&mut bytes, 1);
    identity(&mut bytes, 0xea);
    bytes.extend_from_slice(CATALOG_OPEN);

    let runs = parse_runs(&bytes);
    assert_eq!(runs.len(), 1);
    assert_eq!(
        runs[0]
            .identities()
            .map(|identity| identity.entity_id)
            .collect::<Vec<_>>(),
        [1, 0xea]
    );
}

#[test]
fn retains_a_schema_program_closed_by_the_4d_footer() {
    assert_eq!(&SCHEMA_PROGRAM_FOOTER[1..], SCHEMA_PROGRAM_FOOTER_BODY);
    let mut bytes = Vec::new();
    identity(&mut bytes, 1);
    bytes.extend_from_slice(CATALOG_OPEN);
    bytes.extend_from_slice(SCHEMA_PROGRAM_PREFIX);
    let program_offset = bytes.len();
    bytes.extend_from_slice(&[0x81, 0x04, b'F', b'o', b'o', 0x84, 0xfe]);
    let footer_offset = bytes.len();
    bytes.push(0x4d);
    bytes.extend_from_slice(SCHEMA_PROGRAM_FOOTER_BODY);
    bytes.extend_from_slice(&[0x81, 0x04, b'B', b'a', b'r', 0x84, 0xfe]);

    let runs = parse_runs(&bytes);
    let program = runs[0]
        .schema_program
        .as_ref()
        .expect("4d footer closes the program");
    assert_eq!(program.offset, program_offset);
    assert_eq!(program.boundary_offset, footer_offset);
    assert_eq!(
        program.boundary,
        super::LegacySchemaProgramBoundary::VendorFooter
    );
    assert_eq!(program.bytes, [0x81, 0x04, b'F', b'o', b'o', 0x84, 0xfe]);
    assert_eq!(
        program.identifiers,
        [super::LegacySchemaIdentifier {
            offset: program_offset + 1,
            value: "Foo".to_string(),
        }]
    );

    let mut earlier_4e = Vec::new();
    identity(&mut earlier_4e, 1);
    earlier_4e.extend_from_slice(CATALOG_OPEN);
    earlier_4e.extend_from_slice(SCHEMA_PROGRAM_PREFIX);
    earlier_4e.extend_from_slice(&[0x81, 0x04, b'F', b'o', b'o', 0x84, 0xfe]);
    let earlier_footer = earlier_4e.len();
    earlier_4e.extend_from_slice(SCHEMA_PROGRAM_FOOTER);
    earlier_4e.push(0x4d);
    earlier_4e.extend_from_slice(SCHEMA_PROGRAM_FOOTER_BODY);
    assert_eq!(
        parse_runs(&earlier_4e)[0]
            .schema_program
            .as_ref()
            .expect("earlier 4e footer stays closed")
            .boundary_offset,
        earlier_footer
    );
}

#[test]
fn parses_monotone_identity_suffix_before_legacy_catalog() {
    let mut bytes = vec![0xea, 9, 0, 0, 0, 0x81];
    identity(&mut bytes, 1);
    identity(&mut bytes, 4);
    identity(&mut bytes, 7);
    let catalog_offset = bytes.len();
    bytes.extend_from_slice(CATALOG_OPEN);

    let runs = parse_runs(&bytes);
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].catalog_offset, catalog_offset);
    assert_eq!(
        runs[0]
            .identities()
            .map(|identity| identity.entity_id)
            .collect::<Vec<_>>(),
        [1, 4, 7]
    );
    assert!(runs[0]
        .identities()
        .all(|identity| identity.lead.map(u8::from) == Some(0x81)));
}

#[test]
fn parses_each_admitted_identity_record_lead() {
    let mut bytes = Vec::new();
    for (entity_id, lead) in [(1, 0x81), (2, 0x82), (3, 0xe5), (4, 0xfd)] {
        identity_with_lead(&mut bytes, entity_id, lead);
    }
    bytes.extend_from_slice(CATALOG_OPEN);

    assert_eq!(
        parse_runs(&bytes)[0]
            .identities()
            .map(|identity| (identity.entity_id, identity.lead.map(u8::from)))
            .collect::<Vec<_>>(),
        [
            (1, Some(0x81)),
            (2, Some(0x82)),
            (3, Some(0xe5)),
            (4, Some(0xfd))
        ]
    );
}

#[test]
fn unsupported_record_leads_do_not_split_identity_intervals() {
    let mut bytes = Vec::new();
    identity(&mut bytes, 1);
    identity_with_lead(&mut bytes, 2, 0xe6);
    identity(&mut bytes, 3);
    bytes.extend_from_slice(CATALOG_OPEN);

    assert_eq!(
        parse_runs(&bytes)[0]
            .identities()
            .map(|identity| identity.entity_id)
            .collect::<Vec<_>>(),
        [1, 3]
    );
}

#[test]
fn rejects_suffix_that_does_not_begin_with_identity_one() {
    let mut bytes = Vec::new();
    identity(&mut bytes, 1);
    identity(&mut bytes, 4);
    identity(&mut bytes, 2);
    bytes.extend_from_slice(CATALOG_OPEN);

    assert!(parse_runs(&bytes).is_empty());
}

#[test]
fn schema_program_reads_its_identifier() {
    let mut bytes = Vec::new();
    identity(&mut bytes, 1);
    bytes.extend_from_slice(CATALOG_OPEN);
    bytes.extend_from_slice(SCHEMA_PROGRAM_PREFIX);
    bytes.extend_from_slice(&[4, b'F', b'o', b'o', 0x81, 0xfe]);
    bytes.extend_from_slice(SCHEMA_PROGRAM_FOOTER);
    let catalog_offset = 8;
    let program = super::parse_schema_program(&bytes, catalog_offset, None)
        .expect("fixture has schema program");
    assert_eq!(program.identifiers[0].value, "Foo");
}

#[test]
fn relation_signature_lists_only_in_parameters_as_inputs() {
    let signature = "(#2_ : #Out Real,#1_ : #In Real) : VoidType\n";
    let admitted = super::parse_relation_signature(signature).expect("valid relation signature");
    assert_eq!(admitted.inputs[0].parameter, "#1_");
}

#[test]
fn void_relation_signature_splits_into_output_and_void_type() {
    let signature = super::LegacyRelationSignature {
        inputs: Vec::new(),
        result: super::LegacyRelationResult::Void {
            output: super::LegacyRelationParameter {
                parameter: "#2_".to_string(),
                value_type: "Length".to_string(),
            },
        },
    };
    let (inputs, output, result_type) = signature.into_parts();
    assert!(inputs.is_empty());
    assert_eq!(output.expect("void relation has output").parameter, "#2_");
    assert_eq!(result_type, "VoidType");
}

fn entity_ids(run: &LegacyEntityRun) -> Vec<u32> {
    run.identities()
        .map(|identity| identity.entity_id)
        .collect()
}

#[test]
fn a_delimiter_pattern_that_no_record_opens_is_no_identity() {
    for chance in [1_u32, 2, 7] {
        let mut run = Run::new(&[]);
        run.identity(1).head("Pad", 10);
        run.identity(2);
        let mut octets = vec![0xea];
        octets.extend(chance.to_le_bytes());
        octets.push(0x81);
        run.octets("Memo", &octets).head("Solid", 11);
        run.identity(3);
        let runs = parse_runs(&run.closed());
        assert_eq!(entity_ids(&runs[0]), [1, 2, 3]);
    }
}

#[test]
fn a_run_starts_after_the_opener_that_closes_the_run_before_it() {
    let mut first = Run::new(&[]);
    first.identity(1).head("Pad", 10);
    first.identity(2);
    let mut second = Run::new(&[]);
    second.identity(1).head("Pad", 10);
    second.identity(4);
    let bytes = [first.closed(), second.closed()].concat();
    let runs = parse_runs(&bytes);
    assert_eq!(
        runs.iter().map(entity_ids).collect::<Vec<_>>(),
        [vec![1, 2], vec![1, 4]]
    );
}

#[test]
fn an_identity_follows_each_record_opening() {
    let mut run = Run::new(&[]);
    run.identity(1);
    run.bytes.push(0x07);
    run.name("Extension")
        .selector(5)
        .selector(6)
        .selector(7)
        .selector(800);
    run.bytes.push(0x00);
    run.identity(2);
    run.bytes.push(0x08);
    run.name("Outer").name("Inner").selector(5).selector(6);
    run.identity(3);
    run.bytes.extend([0x03, 0x01]);
    run.name("Unnamed");
    run.identity(4);
    run.bytes.push(0x03);
    run.name("Outer").name("Inner");
    run.identity(5);
    let runs = parse_runs(&run.closed());
    assert_eq!(entity_ids(&runs[0]), [1, 2, 3, 4, 5]);
}

#[test]
fn a_record_lead_depends_on_the_stream_version() {
    for (version, leads, ids) in [
        (9, [0x82, 0xfd, 0xe5], vec![1, 2, 3]),
        (10, [0x82, 0xfd, 0x81], vec![1, 3]),
        (26, [0x81, 0x82, 0x81], vec![1, 2, 3]),
    ] {
        let mut run = Run::in_form(version, false, &[]);
        for ((entity_id, lead), class) in (1..).zip(leads).zip(["Pad", "Hole", "Shaft"]) {
            run.identity_with_lead(entity_id, lead)
                .head(class, entity_id + 9);
        }
        let runs = parse_runs(&run.closed());
        assert_eq!(entity_ids(&runs[0]), ids, "version {version}");
    }
}

/// The native record of a run states a lead for each identity.
#[test]
fn an_early_version_stores_no_record_lead() {
    let mut run = Run::in_form(5, false, &[]);
    run.identity(1).head("Pad", 10);
    run.identity(2).integer("Memo", 3);
    let bytes = run.closed();
    let runs = parse_runs(&bytes);
    assert_eq!(entity_ids(&runs[0]), [1, 2]);
    assert!(runs[0].identities().all(|identity| identity.lead.is_none()));
    let streams = RunStreams::of(&bytes);
    let stored = streams.runs();
    let design = stored[0].records().expect("records");
    assert_eq!(
        design.records[1].field("Memo").map(|field| &field.value),
        Some(&FieldValue::Integer(3))
    );
    assert!(crate::native::CatiaNative::decode(&bytes)
        .legacy_entity_runs
        .is_empty());
}

/// The lead counts the names before the type token.
#[test]
fn a_record_lead_counts_the_names_that_follow_it() {
    let mut run = Run::new(&[]);
    run.identity(1).head("Pad", 10);
    for (entity_id, lead) in [(2, 0x82_u8), (3, 0x83), (4, 0x84)] {
        run.raw(&[0xea])
            .raw(&u32::to_le_bytes(entity_id))
            .raw(&[lead]);
        for extension in 0..lead - 0x81 {
            run.name(&format!("Extension{extension}"));
        }
        run.raw(&[0xfd, 0x90]).head("Pad", entity_id + 9);
    }
    run.identity(5);
    let bytes = run.closed();
    assert_eq!(entity_ids(&parse_runs(&bytes)[0]), [1, 2, 3, 4, 5]);
    let streams = RunStreams::of(&bytes);
    let runs = streams.runs();
    assert!(runs[0].records().expect("records").resolved);
}

/// The bytes `EA … 83` are a stamp and a head tail. The length `12` before them
/// is no name, because its bytes are not printable.
#[test]
fn a_stamp_after_a_length_byte_of_a_value_is_no_identity() {
    let mut run = Run::new(&[]);
    run.identity(1).head("Pad", 10);
    run.identity(2);
    run.raw(&[0x00, 0x12]).raw(&[0x01; 17]);
    run.selector(3).selector(4).selector(5).selector(6000);
    run.raw(&[0x00]);
    run.raw(&[0xea, 0xa7, 0, 1, 0, 0x83]).head("Solid", 11);
    run.identity(3);
    let runs = parse_runs(&run.closed());
    assert_eq!(entity_ids(&runs[0]), [1, 2, 3]);
}

#[test]
fn a_flag_stands_before_the_record_lead_of_a_late_version() {
    for (version, ids) in [(25, vec![1, 3]), (26, vec![1, 2, 3])] {
        let mut run = Run::in_form(version, false, &[]);
        run.identity(1).head("Pad", 10);
        run.raw(&[0xea, 2, 0, 0, 0, 0x01, 0x81, 0xfd, 0x90]);
        run.head("Hole", 11).identity(3);
        let runs = parse_runs(&run.closed());
        assert_eq!(entity_ids(&runs[0]), ids, "version {version}");
    }
}

#[test]
fn a_record_head_can_name_no_class() {
    let mut run = Run::new(&[]);
    run.identity(1).head("Pad", 10);
    run.identity(2).unnamed_head(11);
    run.identity(3);
    let bytes = run.closed();
    assert_eq!(entity_ids(&parse_runs(&bytes)[0]), [1, 2, 3]);
    let streams = RunStreams::of(&bytes);
    let runs = streams.runs();
    let design = runs[0].records().expect("records");
    assert_eq!(design.records[2].class, None);
}

#[test]
fn a_big_endian_stream_stores_big_endian_values_and_little_endian_identities() {
    let mut run = Run::in_form(13, true, &[]);
    run.identity(1).head("Pad", 10);
    run.identity(2)
        .field_real("Depth", 12.5)
        .octets("Memo", &[7; 300])
        .object("Profile", 6000, 0xd4)
        .head("Solid", 11);
    run.identity(300);
    let bytes = run.closed();
    assert_eq!(entity_ids(&parse_runs(&bytes)[0]), [1, 2, 300]);
    let streams = RunStreams::of(&bytes);
    let stored = streams.runs();
    let design = stored[0].records().expect("records in the file");
    let pad = &design.records[1];
    let depth = pad.field("Depth").expect("depth");
    assert_eq!(depth.scalar(), Some(Scalar::Real(12.5)));
    assert_eq!(
        pad.field("Memo").map(|field| &field.value),
        Some(&FieldValue::Octets(&[7; 300]))
    );
    assert_eq!(pad.field("Profile").map(|field| field.selector), Some(6000));
}

#[test]
fn a_fragmented_run_reads_in_logical_order_at_its_file_offsets() {
    let mut run = Run::new(&[]);
    run.identity(1).head("Pad", 10);
    run.identity(2)
        .object("ResultOUT", 11, 0xd8)
        .head("Solid", 11);
    run.identity(3);
    let stream = run.closed();
    let cut = memchr::memmem::find(&stream, b"ResultOUT").expect("role") + 4;
    let (file, starts) = fragmented_catpart(&[&stream[..cut], &stream[cut..]]);
    let runs = parse_runs(&file);
    let [physical] = runs.as_slice() else {
        panic!("one run");
    };
    assert_eq!(entity_ids(physical), [1, 2, 3]);
    let last = physical.identities().last().expect("last identity");
    let logical = memchr::memmem::rfind(&stream, &[0xea, 3, 0, 0, 0]).expect("identity three");
    assert_eq!(last.offset, starts[1] + logical - cut);

    let streams = RunStreams::of(&file);
    let stored = streams.runs();
    let design = stored[0].records().expect("records in the file");
    assert!(design.resolved);
    assert_eq!(design.records[2].offset, last.offset);
    assert!(design.records[1].field("ResultOUT").is_some());
}

/// The second run has no stream header.
#[test]
fn the_runs_of_a_fragmented_stream_have_the_bounds_of_an_unbroken_stream() {
    let mut run = Run::new(&[]);
    run.identity(1).head("Pad", 10);
    run.identity(2);
    let mut stream = run.closed();
    for entity_id in 1..=3 {
        identity(&mut stream, entity_id);
    }
    stream.extend_from_slice(CATALOG_OPEN);
    let (file, _) = fragmented_catpart(&[&stream[..30], &stream[30..]]);
    for bytes in [&stream, &file] {
        let runs = parse_runs(bytes);
        assert_eq!(
            runs.iter().map(entity_ids).collect::<Vec<_>>(),
            [vec![1, 2], vec![1, 2, 3]]
        );
    }
}

#[test]
fn a_page_selector_is_a_record_stamp_and_a_byte_selector_is_none() {
    for (stamp, ids) in [
        (&[0xe0, 0x57][..], vec![1, 2, 3]),
        (&[0x84][..], vec![1, 3]),
    ] {
        let mut run = Run::new(&[]);
        run.identity(1);
        run.bytes.push(0x00);
        run.name("Pad").selector(10).selector(6).selector(7);
        run.bytes.extend(stamp);
        run.bytes.extend([0x0b, 0x05, 0x00, 0x87]);
        run.identity(2).head("Solid", 11);
        run.identity(3);
        let runs = parse_runs(&run.closed());
        assert_eq!(entity_ids(&runs[0]), ids, "stamp {stamp:x?}");
    }
}

/// A directory that lists one fragmented stream many times holds the bytes of
/// one.
#[test]
fn a_repeated_fragmented_stream_is_held_once() {
    let mut stream = CATALOG_OPEN.to_vec();
    stream.resize(200, 0);
    let (file, _) = fragmented_catpart(&[&stream[..90], &stream[90..]]);
    let (_, mut directory) =
        container::parse_outer_stream_directory_with_range(&file).expect("the outer directory");
    let one = directory.descriptors[0].clone();
    directory.descriptors = vec![one; 500];
    let held = container::FragmentedStream::holding(&file, &directory, &[16]);
    let bytes = held
        .iter()
        .map(|stream| stream.bytes().len())
        .sum::<usize>();
    assert!(!held.is_empty());
    assert!(bytes <= file.len());
}
