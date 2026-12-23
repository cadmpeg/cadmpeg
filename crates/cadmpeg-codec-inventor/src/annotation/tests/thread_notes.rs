// SPDX-License-Identifier: Apache-2.0
//! Thread hole notes read through their ISO metric designation.

use cadmpeg_ir::design::parameter::Tolerance as DimensionTolerance;

use super::{
    close, dimension_of, has_note, hole_fixture, losses, push_lp_utf16, push_u16, push_u32, qref,
    run, value_record, Fixture, InventorLossCode, HOLE_VALUE, NOMINAL_AT, OWNER_AT, PLAIN_FLAGS,
    REFERENCE_AT, VALUE_AT,
};

const THREAD_TEXT: &str = "<QTYNOTE><THDCD> - <THRC> \\F2;x\\F1; <THRD>";

/// The fields of one thread hole value record.
struct Thread<'a> {
    size: Vec<u16>,
    designation: Vec<u16>,
    text: &'a str,
    display: u32,
    /// Words between the reference parameter and the size text.
    before: Vec<u32>,
    /// The record ends after its hole parameters.
    cut: bool,
}

fn thread(size: &str, designation: &str) -> Thread<'static> {
    Thread {
        size: size.encode_utf16().collect(),
        designation: designation.encode_utf16().collect(),
        text: THREAD_TEXT,
        display: 0,
        before: Vec::new(),
        cut: false,
    }
}

fn push_units(bytes: &mut Vec<u8>, units: &[u16]) {
    push_u32(bytes, u32::try_from(units.len()).expect("text length"));
    for unit in units {
        push_u16(bytes, *unit);
    }
}

/// A thread hole value record: the size and designation texts before its
/// hole parameters, then three bytes, the tap-drill and class texts, a byte,
/// a u32, its text, and a tolerance block with the slots `±0.025`.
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
    for value in [0.0, 0.0, 0.025, -0.025_f64] {
        bytes.extend(value.to_le_bytes());
    }
    bytes
}

fn thread_fixture(note: &Thread<'_>) -> Fixture {
    let mut fixture = hole_fixture(PLAIN_FLAGS, "\\F2;n\\F1;<HDIA> THRU");
    fixture.put(VALUE_AT, HOLE_VALUE, thread_value(note));
    fixture
}

/// The nominal and tolerance of the one dimension that `note` gives, with
/// the thread loss and no other.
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
fn a_basic_thread_note_states_a_basic_diameter() {
    let note = Thread {
        display: 1,
        ..thread("12", "M12x1.75")
    };
    let (_, tolerance) = read(&thread_fixture(&note));
    assert_eq!(tolerance, Some(DimensionTolerance::Basic));
}

#[test]
fn a_thread_note_states_its_diameter_without_its_nominal_parameter() {
    let mut fixture = thread_fixture(&thread("12", "M12x1.75"));
    fixture.parameters.remove(&NOMINAL_AT);
    let (nominal, _) = read(&fixture);
    assert!(close(nominal, 12.0));
}

#[test]
fn a_thread_note_whose_size_differs_from_its_designation_stays_native() {
    assert_native(&thread("10", "M12x1.75"));
}

#[test]
fn a_thread_note_of_another_standard_stays_native() {
    assert_native(&thread("1/4", "1/4-20 UNC"));
}

#[test]
fn a_metric_designation_without_a_pitch_stays_native() {
    assert_native(&thread("3", "M3"));
}

#[test]
fn a_thread_size_that_is_no_positive_decimal_stays_native() {
    for (size, designation) in [
        ("10", "M1e1x1"),
        ("12", "M+12x1.75"),
        (".5", "M.5x0.1"),
        ("0", "M0x0.5"),
    ] {
        assert_native(&thread(size, designation));
    }
}

#[test]
fn a_thread_pitch_that_is_no_positive_decimal_stays_native() {
    for designation in ["M12xA", "M12x0", "M12x"] {
        assert_native(&thread("12", designation));
    }
}

#[test]
fn a_thread_note_whose_text_shows_no_thread_designation_stays_native() {
    assert_native(&Thread {
        text: "<QTYNOTE><HDIA> THRU",
        ..thread("12", "M12x1.75")
    });
}

/// The four units `2, 0, 'M', '3'` also end in the two units `M3` that the
/// u32 `2` before them counts.
#[test]
fn a_thread_text_that_two_counts_frame_stays_native() {
    let mut note = thread("3", "M3x0.5");
    note.designation = [2, 0].into_iter().chain("M3x0.5".encode_utf16()).collect();
    assert_native(&note);
}

#[test]
fn a_thread_text_longer_than_the_bound_stays_native() {
    let designation = format!("M12x1.{}", "5".repeat(59));
    assert_eq!(designation.len(), 65);
    assert_native(&thread("12", &designation));
}

#[test]
fn a_thread_text_that_is_no_utf16_stays_native() {
    let mut note = thread("12", "M12x1.75");
    note.designation = vec![
        u16::from(b'M'),
        0xd800,
        u16::from(b'2'),
        u16::from(b'x'),
        u16::from(b'1'),
    ];
    assert_native(&note);
}

#[test]
fn a_thread_record_that_ends_after_its_hole_parameters_stays_native() {
    assert_native(&Thread {
        cut: true,
        ..thread("12", "M12x1.75")
    });
}

#[test]
fn a_thread_note_after_an_earlier_parameter_run_stays_native() {
    assert_native(&Thread {
        before: vec![qref(REFERENCE_AT); 4],
        ..thread("12", "M12x1.75")
    });
}
