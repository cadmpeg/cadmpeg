// SPDX-License-Identifier: Apache-2.0
//! Thread hole notes read through their ISO metric designation.

use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::parameter::Tolerance as DimensionTolerance;
use cadmpeg_ir::pmi::PmiAnnotation;

use super::{
    close, dimension_of, has_note, hole_fixture, length_option, losses, push_lp_utf16, push_u16,
    push_u32, qref, run, value_record, Fixture, InventorLossCode, Outcome, HOLE_VALUE, NOMINAL_AT,
    OWNER_AT, PLAIN_FLAGS, REFERENCE_AT, VALUE_AT,
};

const THREAD_TEXT: &str = "<QTYNOTE><THDCD> - <THRC> \\F2;x\\F1; <THRD>";

struct Thread<'a> {
    size: Vec<u16>,
    designation: Vec<u16>,
    text: &'a str,
    display: u32,
    before: Vec<u32>,
    cut: bool,
    deviations: [f64; 2],
}

fn thread(size: &str, designation: &str) -> Thread<'static> {
    Thread {
        size: size.encode_utf16().collect(),
        designation: designation.encode_utf16().collect(),
        text: THREAD_TEXT,
        display: 0,
        before: Vec::new(),
        cut: false,
        deviations: [0.0, 0.0],
    }
}

fn push_units(bytes: &mut Vec<u8>, units: &[u16]) {
    push_u32(bytes, u32::try_from(units.len()).expect("text length"));
    for unit in units {
        push_u16(bytes, *unit);
    }
}

fn thread_value(note: &Thread<'_>) -> Vec<u8> {
    let mut bytes = value_record(1, 0, note.display, 0.0, 0.0);
    for word in &note.before {
        push_u32(&mut bytes, *word);
    }
    push_units(&mut bytes, &note.size);
    push_units(&mut bytes, &note.designation);
    for _ in 0..4 {
        push_u32(&mut bytes, qref(REFERENCE_AT));
    }
    if note.cut {
        return bytes;
    }
    bytes.extend([1, 1, 0]);
    push_lp_utf16(&mut bytes, "10.25");
    push_lp_utf16(&mut bytes, "6H");
    bytes.push(1);
    push_u32(&mut bytes, 0);
    push_lp_utf16(&mut bytes, note.text);
    for word in [0, 0, 3, 0] {
        push_u32(&mut bytes, word);
    }
    let [upper, lower] = note.deviations;
    for value in [upper, lower, 0.0, 0.0, 0.025, -0.025, 0.0, 0.0] {
        bytes.extend(value.to_le_bytes());
    }
    bytes
}

fn thread_fixture(note: &Thread<'_>) -> Fixture {
    let mut fixture = hole_fixture(PLAIN_FLAGS, "\\F2;n\\F1;<HDIA> THRU");
    fixture.put(VALUE_AT, HOLE_VALUE, thread_value(note));
    fixture
}

fn read(fixture: &Fixture) -> (f64, Option<DimensionTolerance>) {
    let (annotations, outcome) = run(fixture, OWNER_AT);
    let dimension = dimension_of(&annotations[0]);
    assert_eq!(losses(&outcome).len(), 1);
    assert!(has_note(
        &outcome,
        InventorLossCode::PmiThreadDiameterAssumed
    ));
    (
        dimension.literal_nominal().expect("nominal").value.get(),
        dimension.tolerance.clone(),
    )
}

fn assert_native(note: &Thread<'_>) {
    let (annotations, outcome) = run(&thread_fixture(note), OWNER_AT);
    assert!(annotations.is_empty());
    assert!(has_note(&outcome, InventorLossCode::PmiRecordMalformed));
    assert!(!has_note(
        &outcome,
        InventorLossCode::PmiThreadDiameterAssumed
    ));
}

#[test]
fn a_thread_hole_note_states_the_size_of_its_metric_designation() {
    for (size, designation, diameter) in [
        ("12", "M12x1.75", 12.0),
        ("3", "M3x0.5", 3.0),
        ("12.5", "M12.5x1.5", 12.5),
    ] {
        let (nominal, tolerance) = read(&thread_fixture(&thread(size, designation)));
        assert!(close(nominal, diameter), "{designation}: {nominal}");
        assert!(tolerance.is_none(), "{designation}");
    }
}

#[test]
fn a_thread_note_whose_size_differs_from_its_designation_stays_native() {
    assert_native(&thread("10", "M12x1.75"));
}

#[test]
fn a_thread_text_that_two_counts_frame_stays_native() {
    let mut note = thread("3", "M3x0.5");
    note.designation = [2, 0].into_iter().chain("M3x0.5".encode_utf16()).collect();
    assert_native(&note);
}

fn annotation_of(note: &Thread<'_>, bore: f64) -> (PmiAnnotation, Outcome) {
    let mut fixture = thread_fixture(note);
    fixture.parameters.insert(NOMINAL_AT, bore);
    fixture.parameters.insert(REFERENCE_AT, 2.0);
    let (annotations, outcome) = run(&fixture, OWNER_AT);
    let [annotation] = <[_; 1]>::try_from(annotations).expect("one annotation");
    (annotation, outcome)
}

#[test]
fn a_bore_of_the_minor_diameter_verifies_the_thread_note() {
    for (size, designation, bore) in [("12", "M12x1.75", 1.0106), ("3", "M3x0.5", 0.2459)] {
        let (annotation, outcome) = annotation_of(&thread(size, designation), bore);
        assert!(losses(&outcome).is_empty(), "{designation}");
        let nominal = dimension_of(&annotation)
            .literal_nominal()
            .expect("nominal");
        assert!(close(
            nominal.value.get(),
            size.parse().expect("decimal size")
        ));
        let option = |name| annotation.native_options.get(&name);
        for (name, text) in [
            (
                cadmpeg_ir::codec_name!("inventor:thread_designation"),
                designation,
            ),
            (cadmpeg_ir::codec_name!("inventor:thread_class"), "6H"),
            (cadmpeg_ir::codec_name!("inventor:tap_drill"), "10.25"),
        ] {
            assert_eq!(option(name), Some(&NativeOption::text(text)));
        }
        for (name, length) in [
            (
                cadmpeg_ir::codec_name!("inventor:hole_diameter"),
                bore * crate::units::MM_PER_CM,
            ),
            (cadmpeg_ir::codec_name!("inventor:hole_depth"), 20.0),
            (cadmpeg_ir::codec_name!("inventor:thread_depth"), 20.0),
        ] {
            assert_eq!(option(name), Some(&length_option(length)));
        }
    }
}

#[test]
fn a_thread_note_without_the_minor_diameter_or_with_a_tolerance_stays_assumed() {
    let plain = thread("12", "M12x1.75");
    let mut toleranced = thread("12", "M12x1.75");
    toleranced.deviations = [0.01, -0.01];
    for (note, bore) in [(&plain, 1.0112), (&plain, 1.2), (&toleranced, 1.0106)] {
        let (annotation, outcome) = annotation_of(note, bore);
        assert!(has_note(
            &outcome,
            InventorLossCode::PmiThreadDiameterAssumed
        ));
        assert!(dimension_of(&annotation).tolerance.is_none());
    }
}

#[test]
fn a_thread_hole_note_accepts_decimal_comma_and_flags_ambiguous_grouping() {
    let (nominal, _) = read(&thread_fixture(&thread("12,5", "M12,5x1,5")));
    assert!(close(nominal, 12.5));

    let (annotations, outcome) = run(&thread_fixture(&thread("12", "M12x1,250")), OWNER_AT);
    let dimension = dimension_of(&annotations[0]);
    assert!(close(
        dimension.literal_nominal().expect("nominal").value.get(),
        12.0
    ));
    assert!(has_note(
        &outcome,
        InventorLossCode::PmiThreadDecimalCommaAssumed
    ));
}
