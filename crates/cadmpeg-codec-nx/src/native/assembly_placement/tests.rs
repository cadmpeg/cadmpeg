// SPDX-License-Identifier: Apache-2.0
//! Placement atom, frame, and wire admission invariants.

use super::*;
use cadmpeg_core::serde_erase::json;

fn frame() -> Vec<u8> {
    let mut bytes = MAGIC_VALUE.to_vec();
    bytes.extend([1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0]);
    bytes.extend([0, 0, 0, 1, 63, 0xf0, 0, 0, 0]);
    bytes.extend(b"\x03\x03A\0\x03\x2601234567-89ab-cdef-0123-456789abcdef\0");
    bytes
}

#[test]
fn placement_atoms_repeat_the_third_byte_and_preserve_signed_zero() {
    for (raw, value) in [
        (&[0][..], 0.0_f64),
        (&[1][..], 1.0),
        (&[0x80][..], -0.0),
        (&[0x81][..], -1.0),
        (&[0xd0, 0, 0, 0][..], -0.5),
        (&[0x50, 0x18, 0, 0][..], 1.5),
        (&[0x50, 0x11, 0x99, 0x9a][..], 1.1),
        (&[0xd0, 0x11, 0x99, 0x9a][..], -1.1),
        (&[0x30, 0x28, 0, 0, 0, 0, 0, 0][..], 3.0),
    ] {
        let mut view = View::over_retained(raw);
        assert_eq!(matrix_atom(&mut view).unwrap().to_bits(), value.to_bits());
        assert!(view.is_empty());
        for length in 0..raw.len() {
            assert!(matrix_atom(&mut View::over_retained(&raw[..length])).is_none());
        }
    }
    assert!(matrix_atom(&mut View::over_retained(&[0x10])).is_none());
    assert!(matrix_atom(&mut View::over_retained(&[0x6f, 0xff, 0, 0])).is_none());
}

#[test]
fn placement_frame_requires_complete_text_terminators_and_proper_rotation() {
    let bytes = frame();
    let parsed = parse_frame(View::over_retained(&bytes)).unwrap();
    assert_eq!(parsed.length, bytes.len());
    assert_eq!(parsed.label, "A");
    assert_eq!(
        parsed.matrix,
        [1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0.]
    );
    for length in 0..bytes.len() {
        assert!(parse_frame(View::over_retained(&bytes[..length])).is_none());
    }
    let mut reflection = bytes.clone();
    reflection[4] = 0x81;
    assert!(parse_frame(View::over_retained(&reflection)).is_none());
    let mut malformed = bytes;
    *malformed.last_mut().unwrap() = 1;
    assert!(parse_frame(View::over_retained(&malformed)).is_none());
}

#[test]
fn placement_frame_reads_weight_wide_reference_and_identifier_text() {
    let mut bytes = MAGIC_VALUE.to_vec();
    bytes.extend([1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0]);
    bytes.extend([0, 0, 0, 0x30, 0x28, 0, 0, 0, 0, 0, 0]);
    bytes.extend([0x3f, 0xf1, 1, 2, 0x41, 0xff]);
    bytes.extend(b"\x03\x03A\0\x03\x0chost.1.0.2\0");
    let parsed = parse_frame(View::over_retained(&bytes)).unwrap();
    assert_eq!(parsed.length, bytes.len());
    assert_eq!(parsed.weight.to_bits(), 3.0_f64.to_bits());
    assert_eq!(parsed.part_reference, 0x102);
    assert_eq!(parsed.identity, "host.1.0.2");

    let mut narrow_wide = bytes.clone();
    narrow_wide[29..31].copy_from_slice(&[0, 0xff]);
    assert!(parse_frame(View::over_retained(&narrow_wide)).is_none());
    let mut negative = bytes.clone();
    negative[19] = 0xb0;
    assert!(parse_frame(View::over_retained(&negative)).is_none());
    let mut projective = bytes.clone();
    projective[18] = 1;
    assert!(parse_frame(View::over_retained(&projective)).is_none());
    let mut empty_identity = bytes[..bytes.len() - 13].to_vec();
    empty_identity.extend([3, 2, 0]);
    assert!(parse_frame(View::over_retained(&empty_identity)).is_none());
}

#[test]
fn placement_trailer_reads_two_byte_compact_indices_around_the_part_reference() {
    let narrow = frame();
    let lead = narrow.iter().position(|&byte| byte == 63).unwrap();
    assert_eq!(&narrow[lead..lead + 5], &[63, 0xf0, 0, 0, 0]);
    let mut wide = narrow[..lead].to_vec();
    wide.extend([0x80, 1, 0xf0, 7, 0x81, 0x00, 0xff]);
    wide.extend(&narrow[lead + 5..]);
    let parsed = parse_frame(View::over_retained(&wide)).unwrap();
    assert_eq!(parsed.length, wide.len());
    assert_eq!(parsed.part_reference, 7);
    assert_eq!(parsed.label, "A");

    let mut null_lead = narrow.clone();
    null_lead[lead] = 0xff;
    assert_eq!(
        parse_frame(View::over_retained(&null_lead)).unwrap().length,
        narrow.len()
    );
    let mut unpaired_lead = narrow.clone();
    unpaired_lead[lead] = 0x80;
    assert!(parse_frame(View::over_retained(&unpaired_lead)).is_none());
    for length in 0..wide.len() {
        assert!(parse_frame(View::over_retained(&wide[..length])).is_none());
    }
}

#[test]
fn placement_wire_reads_the_one_zero_written_for_a_negative_zero_atom() {
    let mut raw = frame();
    raw[MAGIC_VALUE.len() + 1] = 0x80;
    let parsed = parse_frame(View::over_retained(&raw)).unwrap();
    assert_eq!(parsed.matrix[1].to_bits(), (-0.0_f64).to_bits());
    let wire = cadmpeg_core::json!({
        "id":"nx:assembly:placement#123", "raw_frame":NativeBytes::new(raw.as_slice()),
        "matrix":[1.,0.,0.,0., 0.,1.,0.,0., 0.,0.,1.,0.],
        "weight":1.0, "part_reference":0,
        "label":"A", "identity":"01234567-89ab-cdef-0123-456789abcdef",
        "source_entry":ENTRY_NAME, "source_offset":123,
    });
    let record: AssemblyPlacement = json::from_value(wire.clone()).unwrap();
    assert_eq!(record.raw_frame.as_ref(), raw.as_slice());
    let mut moved = wire;
    moved["matrix"][1] = cadmpeg_core::json!(0.5);
    assert!(json::from_value::<AssemblyPlacement>(moved).is_err());
}

#[test]
fn placement_wire_rejects_derived_field_and_source_identity_changes() {
    let raw = frame();
    let wire = cadmpeg_core::json!({
        "id":"nx:assembly:placement#123", "raw_frame":NativeBytes::new(raw.as_slice()),
        "matrix":[1.,0.,0.,0., 0.,1.,0.,0., 0.,0.,1.,0.],
        "weight":1.0, "part_reference":0,
        "label":"A", "identity":"01234567-89ab-cdef-0123-456789abcdef",
        "source_entry":ENTRY_NAME, "source_offset":123,
    });
    let record: AssemblyPlacement = json::from_value(wire.clone()).unwrap();
    assert_eq!(json::to_value(record).unwrap(), wire);
    let mut null_reference = wire.clone();
    null_reference["object_record"] = serde_json::Value::Null;
    assert!(json::from_value::<AssemblyPlacement>(null_reference).is_err());
    for (field, value) in [
        ("id", cadmpeg_core::json!("nx:assembly:placement#124")),
        (
            "source_entry",
            cadmpeg_core::json!("/Root/FastLoad/Structure"),
        ),
        ("label", cadmpeg_core::json!("B")),
        (
            "identity",
            cadmpeg_core::json!("11234567-89ab-cdef-0123-456789abcdef"),
        ),
        ("weight", cadmpeg_core::json!(2.0)),
        ("part_reference", cadmpeg_core::json!(1)),
    ] {
        let mut changed = wire.clone();
        changed[field] = value;
        assert!(json::from_value::<AssemblyPlacement>(changed).is_err());
    }
    let mut changed = wire;
    changed["matrix"][3] = cadmpeg_core::json!(1.0);
    assert!(json::from_value::<AssemblyPlacement>(changed).is_err());
}

#[test]
fn placement_object_binding_requires_one_nearest_record_that_holds_the_frame() {
    let raw = frame();
    let placement = |offset: u64| -> AssemblyPlacement {
        json::from_value(cadmpeg_core::json!({
            "id":format!("nx:assembly:placement#{offset}"), "raw_frame":NativeBytes::new(raw.as_slice()),
            "matrix":[1.,0.,0.,0., 0.,1.,0.,0., 0.,0.,1.,0.],
            "weight":1.0, "part_reference":0,
        "label":"A", "identity":"01234567-89ab-cdef-0123-456789abcdef",
            "source_entry":ENTRY_NAME, "source_offset":offset,
        })).unwrap()
    };
    let object = |id: &str, offset: u64, length: usize| -> ObjectRecord {
        json::from_value(cadmpeg_core::json!({
            "id":id, "object_id":17, "object_id_source_offset":16,
            "section_ordinal":0, "record_ordinal":0, "section_offset":0,
            "byte_len":length, "sha256":"0000000000000000000000000000000000000000000000000000000000000000",
            "source_entry":ENTRY_NAME, "source_offset":offset,
        })).unwrap()
    };
    let mut placements = vec![placement(100), placement(300), placement(500)];
    let records = vec![
        object("second", 300, raw.len()),
        object("first", 100, raw.len() + 7),
        object("short", 500, raw.len() - 1),
    ];
    bind_object_records(&mut placements, &records);
    assert_eq!(placements[0].object_record.as_deref(), Some("first"));
    assert_eq!(placements[1].object_record.as_deref(), Some("second"));
    assert_eq!(placements[2].object_record, None);

    let mut inner = vec![placement(102), placement(310)];
    bind_object_records(&mut inner, &records);
    assert_eq!(inner[0].object_record.as_deref(), Some("first"));
    assert_eq!(inner[1].object_record, None);

    let mut ambiguous = records;
    ambiguous.push(object("duplicate", 100, raw.len()));
    bind_object_records(&mut placements, &ambiguous);
    assert_eq!(placements[0].object_record, None);
    assert_eq!(placements[1].object_record.as_deref(), Some("second"));
}
#[test]
fn placement_object_binding_requires_one_complete_record_at_the_frame_start() {
    let raw = frame();
    let placement = |offset: u64| -> AssemblyPlacement {
        json::from_value(cadmpeg_core::json!({
            "id":format!("nx:assembly:placement#{offset}"), "raw_frame":NativeBytes::new(raw.as_slice()),
            "matrix":[1.,0.,0.,0., 0.,1.,0.,0., 0.,0.,1.,0.],
            "weight":1.0, "part_reference":0, "label":"A", "identity":"01234567-89ab-cdef-0123-456789abcdef",
            "source_entry":ENTRY_NAME, "source_offset":offset,
        })).unwrap()
    };
    let object = |id: &str, offset: u64, length: usize| -> ObjectRecord {
        json::from_value(cadmpeg_core::json!({
            "id":id, "object_id":17, "object_id_source_offset":16,
            "section_ordinal":0, "record_ordinal":0, "section_offset":0,
            "byte_len":length, "sha256":"0000000000000000000000000000000000000000000000000000000000000000",
            "source_entry":ENTRY_NAME, "source_offset":offset,
        })).unwrap()
    };
    let mut placements = vec![placement(100), placement(300), placement(500)];
    let records = vec![
        object("second", 300, raw.len()),
        object("first", 100, raw.len() + 7),
        object("short", 500, raw.len() - 1),
    ];
    bind_object_records(&mut placements, &records);
    assert_eq!(placements[0].object_record.as_deref(), Some("first"));
    assert_eq!(placements[1].object_record.as_deref(), Some("second"));
    assert_eq!(placements[2].object_record, None);

    let mut ambiguous = records;
    ambiguous.push(object("duplicate", 100, raw.len()));
    bind_object_records(&mut placements, &ambiguous);
    assert_eq!(placements[0].object_record, None);
    assert_eq!(placements[1].object_record.as_deref(), Some("second"));
}
