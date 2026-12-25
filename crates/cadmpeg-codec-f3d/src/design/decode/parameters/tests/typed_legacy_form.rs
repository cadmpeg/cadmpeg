// SPDX-License-Identifier: Apache-2.0
//! The typed legacy parameter form beside the typed compact form.

use super::super::{parse_typed_compact_design_parameter, parse_typed_legacy_design_parameter};
use super::*;

const PARAMETER_OWNER_TYPE: &str = "D91D429C-1BB5-4640-B49F-69AF14F463E9";

/// The typed parameter forms, which differ in the zero run after the indexed
/// header.
#[derive(Clone, Copy)]
enum Form {
    Compact,
    Legacy,
}

impl Form {
    /// Offset of the owner reference, where the payload after the zero run
    /// and the source ordinal begins.
    fn owner_at(self) -> usize {
        let zero_run = match self {
            Form::Compact => 15,
            Form::Legacy => 14,
        };
        11 + zero_run + 4
    }
}

struct Fields<'a> {
    ordinal: u32,
    owner: u64,
    owner_type: &'a str,
    expression: &'a str,
    source_kind: &'a str,
    unit: &'a str,
    name: &'a str,
    value: f64,
}

const RADIUS: Fields<'static> = Fields {
    ordinal: 20,
    owner: 54738,
    owner_type: PARAMETER_OWNER_TYPE,
    expression: "2.00 mm",
    source_kind: "Radius",
    unit: "mm",
    name: "d20",
    value: 0.2,
};

/// An owned typed parameter frame: the indexed header, the zero run of
/// `form`, the source ordinal, the typed owner reference with its zero flag
/// bytes, the expression and five zero bytes, the source kind, the unit, the
/// name, the evaluated scalar, and the 52-byte typed parameter tail.
fn typed_frame(form: Form, fields: &Fields<'_>) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&3u32.to_le_bytes());
    out.extend_from_slice(b"355");
    out.extend_from_slice(&54739u32.to_le_bytes());
    out.resize(form.owner_at() - 4, 0);
    out.extend_from_slice(&fields.ordinal.to_le_bytes());
    typed_local_reference(&mut out, fields.owner, fields.owner_type);
    lp_utf16(&mut out, fields.expression);
    out.extend_from_slice(&[0; 5]);
    lp_utf16(&mut out, fields.source_kind);
    lp_utf16(&mut out, fields.unit);
    lp_utf16(&mut out, fields.name);
    out.extend_from_slice(&fields.value.to_le_bytes());
    out.push(0);
    typed_local_reference(&mut out, 18, TYPED_PARAMETER_TAIL_TYPE);
    out
}

fn legacy_reading(frame: &[u8]) -> bool {
    parse_typed_legacy_design_parameter(frame, "355".to_owned().try_into().unwrap(), 54739)
        .unwrap()
        .is_some()
}

fn compact_reading(frame: &[u8]) -> bool {
    parse_typed_compact_design_parameter(frame, "355".to_owned().try_into().unwrap(), 54739)
        .unwrap()
        .is_some()
}

#[test]
fn a_typed_legacy_frame_reads_every_stored_field() {
    let frame = typed_frame(Form::Legacy, &RADIUS);
    assert_eq!(frame[11..25], [0; 14]);
    assert_eq!(frame[29], 1);
    assert_eq!(frame[38..42], 36u32.to_le_bytes());
    assert_eq!(&frame[42..78], PARAMETER_OWNER_TYPE.as_bytes());
    assert_eq!(frame[78..80], [0, 0]);
    let parameter = parse_design_parameter_record(&frame).expect("typed legacy parameter");
    assert_eq!(parameter.record_index, 54739);
    assert_eq!(parameter.source_ordinal, 20);
    assert_eq!(parameter.owner_record_index(), Some(54738));
    assert_eq!(parameter.expression(), "2.00 mm");
    assert_eq!(parameter.expression_offset(), 84);
    assert_eq!(parameter.source_kind().as_str(), "Radius");
    let unit = parameter.unit().expect("unit token");
    assert_eq!(unit.value, "mm");
    assert_eq!(unit.offset, 84 + 14 + 5 + 4 + 12 + 4);
    assert_eq!(parameter.name(), "d20");
    assert_eq!(parameter.evaluated_value().get(), 0.2);
    assert_eq!(
        parameter.evaluated_value_offset(),
        u64::try_from(frame.len() - 60).unwrap()
    );
}

#[test]
fn the_scalar_offset_parity_separates_the_two_typed_forms() {
    for expression in ["1", "2.00 mm", "d1 * 2"] {
        for unit in ["", "mm", "deg"] {
            let fields = Fields {
                expression,
                unit,
                ..RADIUS
            };
            let compact = typed_frame(Form::Compact, &fields);
            let legacy = typed_frame(Form::Legacy, &fields);
            assert_eq!((compact.len() - 60) % 2, 0);
            assert_eq!((legacy.len() - 60) % 2, 1);
            assert!(compact_reading(&compact) && !legacy_reading(&compact));
            assert!(legacy_reading(&legacy) && !compact_reading(&legacy));
        }
    }
}

#[test]
fn a_typed_legacy_frame_bounds_its_expression_kind_and_name() {
    let long = "x".repeat(257);
    let widest = "x".repeat(256);
    for (field, fields, reads) in [
        (
            "empty expression",
            Fields {
                expression: "",
                ..RADIUS
            },
            false,
        ),
        (
            "widest expression",
            Fields {
                expression: &widest,
                ..RADIUS
            },
            true,
        ),
        (
            "long expression",
            Fields {
                expression: &long,
                ..RADIUS
            },
            false,
        ),
        (
            "empty source kind",
            Fields {
                source_kind: "",
                ..RADIUS
            },
            false,
        ),
        (
            "widest source kind",
            Fields {
                source_kind: &widest,
                ..RADIUS
            },
            true,
        ),
        (
            "long source kind",
            Fields {
                source_kind: &long,
                ..RADIUS
            },
            false,
        ),
        ("empty name", Fields { name: "", ..RADIUS }, true),
        (
            "widest name",
            Fields {
                name: &widest,
                ..RADIUS
            },
            true,
        ),
        (
            "long name",
            Fields {
                name: &long,
                ..RADIUS
            },
            false,
        ),
    ] {
        assert_eq!(
            legacy_reading(&typed_frame(Form::Legacy, &fields)),
            reads,
            "{field}"
        );
    }
}
