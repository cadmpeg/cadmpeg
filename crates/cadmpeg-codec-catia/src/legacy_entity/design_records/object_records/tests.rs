// SPDX-License-Identifier: Apache-2.0
use cadmpeg_core::decode::test_support::work_charged;

use super::{ObjectRecord, Reference, READS};
use crate::legacy_entity::RunStreams;
use crate::test_support::test_legacy_run::Run;

fn read(version: u8, write: impl Fn(&mut Run)) -> Option<ObjectRecord<'static>> {
    let mut run = Run::in_form(version, false, &[]);
    run.typed_identity(1, &[0x81]).head("Pad", 10);
    run.typed_identity(2, &[0x81]).integer("Memo", 1);
    run.open_objects();
    write(&mut run);
    let bytes: &'static [u8] = run.bytes.leak();
    let streams: &'static _ = Box::leak(Box::new(RunStreams::of(bytes)));
    let runs = streams.runs();
    let design = runs.first()?.records()?;
    assert!(design.resolved);
    design.records.get(1)?.object.clone()
}

fn links(version: u8, value: &[u8]) -> Option<Vec<Reference<'static>>> {
    let object = read(version, |run| {
        run.raw(&[0x00, 0xfe, 0xfe])
            .name("Other")
            .raw(&[0xfe])
            .name("Links")
            .raw(value)
            .raw(&[0xfe]);
    })?;
    object.references("Links")
}

#[test]
fn a_field_stores_a_list_or_one_reference() {
    use Reference::Entity;
    assert_eq!(links(19, &[0x81, 0x81]), Some(vec![]));
    assert_eq!(
        links(19, &[0x83, 0x81, 0x85, 0xfb, 0x05, 0x86]),
        Some(vec![Entity(4), Entity(5)])
    );
    assert_eq!(links(19, &[0x85]), Some(vec![Entity(4)]));
    assert_eq!(links(19, &[0x05, 0x85]), Some(vec![Entity(4)]));
    assert_eq!(
        links(19, &[0x7f, 0x81, 0x83, 0x85, 0x86, 0x83, 0x87, 0x88]),
        None
    );
}

#[test]
fn a_late_version_stores_an_identity_after_each_item() {
    use Reference::Entity;
    let value = [0x83, 0x81, 0x85, 0x91, 0x86, 0x92];
    assert_eq!(links(26, &value), Some(vec![Entity(4), Entity(5)]));
    assert_eq!(links(25, &value), None);
}

#[test]
fn a_reference_can_store_a_document_or_an_identifier() {
    let link = [0xe5, 3, 0, 0, 0, 0xaa, 0xbb, 0xcc, 0x85];
    assert_eq!(
        links(19, &link),
        Some(vec![Reference::Document(&[0xaa, 0xbb, 0xcc])])
    );
    let link = [0x07, 0x85, 0xe5, 3, 0, 0, 0, 0xaa, 0xbb, 0xcc];
    assert_eq!(
        links(19, &link),
        Some(vec![Reference::Document(&[0xaa, 0xbb, 0xcc])])
    );
    let mut identifier = vec![0xf6];
    identifier.extend([0x55; 16]);
    identifier.push(0x85);
    assert_eq!(
        links(19, &identifier),
        Some(vec![Reference::Identifier(&[0x55; 16])])
    );
}

#[test]
fn a_member_and_a_list_prefix_enter_the_string_table() {
    let object = read(19, |run| {
        run.raw(&[0x00, 0xfe, 0xfe])
            .name("Other")
            .raw(&[0xfe])
            .name("Links")
            .raw(&[0x83, 0x81])
            .name("1_2_")
            .raw(&[0xfd, 0x85])
            .name("Member")
            .raw(&[0x86])
            .name("Memo")
            .raw(&[0x87])
            .name("Last")
            .raw(&[0x88, 0xfe]);
    })
    .expect("object record");
    assert_eq!(
        object.references("Links"),
        Some(vec![Reference::Entity(4), Reference::Entity(5)])
    );
    assert_eq!(object.references("Memo"), Some(vec![Reference::Entity(6)]));
    assert_eq!(object.references("Last"), Some(vec![Reference::Entity(7)]));
}

#[test]
fn the_selectors_of_parallel_lists_are_charged() {
    const COUNT: u32 = 1 << 12;
    let texts = (10..99).map(|text| format!("N{text}")).collect::<Vec<_>>();
    let texts = texts.iter().map(String::as_str).collect::<Vec<_>>();
    let read = |ambiguous: usize, end: &[u8]| {
        let mut run = Run::in_form(19, false, &texts);
        run.typed_identity(1, &[0x81]).head("Pad", 10);
        run.typed_identity(2, &[0x81]).integer("Memo", 1);
        run.open_objects();
        run.raw(&[0x00, 0xfe, 0xfe]).name("Pad").raw(&[0xfe]);
        run.raw(&[0x90, 0x81, 0x81, 0x90, 0x81, 0x81].repeat(ambiguous));
        run.raw(&[0x90, 0x7f, 0x81]);
        for _ in 0..2 {
            run.selector(COUNT);
            run.raw(&[0x84].repeat(usize::try_from(COUNT).expect("a small count")));
        }
        run.raw(end);
        let (stated, work) = work_charged(|| {
            let streams = RunStreams::of(&run.bytes);
            let runs = streams.runs();
            let design = runs[0].records().expect("the design records");
            design.records[1].object.is_some()
        });
        let limit = u64::try_from(run.bytes.len() * READS).expect("a small limit");
        (stated, work, limit)
    };
    let (stated, work, limit) = read(0, &[0xfe]);
    assert!(stated);
    assert!((u64::from(2 * COUNT)..=limit).contains(&work), "{work}");
    let (stated, work, limit) = read(64, &[]);
    assert!(!stated);
    assert!(work <= 2 * limit, "{work} reads");
}

#[test]
fn a_record_after_an_unread_one_states_nothing() {
    let mut run = Run::new(&[]);
    run.identity(1).head("Pad", 10);
    for entity in 2..5 {
        run.typed_identity(entity, &[0x81]).object("Links", 8, 0xd4);
        if entity != 4 {
            run.head("Pad", 10);
        }
    }
    run.open_objects();
    let record = |run: &mut Run, value: &[u8]| {
        run.raw(&[0x00, 0xfe, 0xfe])
            .name("Pad")
            .raw(&[0xfe])
            .name("Links")
            .raw(value)
            .raw(&[0xfe]);
    };
    record(&mut run, &[0x85]);
    record(&mut run, &[0x00]);
    record(&mut run, &[0x85]);
    let streams = RunStreams::of(&run.bytes);
    let runs = streams.runs();
    let design = runs[0].records().expect("the design records");
    let stated = design
        .records
        .iter()
        .map(|record| record.object.is_some())
        .collect::<Vec<_>>();
    assert_eq!(stated, [false, true, false, false]);
}

#[test]
fn a_truncated_binary64_display_property_is_rejected() {
    let mut run = Run::in_form(19, false, &[]);
    run.typed_identity(1, &[0x81]).head("Pad", 10);
    run.typed_identity(2, &[0x81]).integer("Memo", 1);
    run.open_objects();
    run.raw(&[0x00, 0xfe, 0xfe]).name("Pad").raw(&[0xfe, 0xfe]);
    run.selector(0)
        .selector(1)
        .name("VPGlobal")
        .raw(&[0x87, 0xe6, 1, 2, 3, 4]);
    let streams = RunStreams::of(&run.bytes);
    let runs = streams.runs();
    let design = runs[0].records().expect("design records");
    assert!(design
        .records
        .iter()
        .all(|record| record.display.is_empty()));
}
