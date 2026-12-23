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
fn a_typed_legacy_frame_admits_an_empty_unit_and_any_owner_type() {
    let frame = typed_frame(
        Form::Legacy,
        &Fields {
            owner_type: "A085449A-0000-4000-8000-000000000001",
            source_kind: "countU",
            unit: "",
            expression: "4",
            name: "d3",
            value: 4.0,
            ..RADIUS
        },
    );
    let parameter = parse_design_parameter_record(&frame).expect("count parameter");
    assert_eq!(parameter.owner_record_index(), Some(54738));
    assert!(parameter.unit().is_none());
    assert_eq!(parameter.evaluated_value().get(), 4.0);
}

#[test]
fn a_legacy_ordinal_with_a_zero_low_byte_reads_as_the_legacy_form() {
    let frame = typed_frame(
        Form::Legacy,
        &Fields {
            ordinal: 256,
            ..RADIUS
        },
    );
    assert_eq!(frame[11..26], [0; 15]);
    assert!(!compact_reading(&frame));
    let parameter = parse_design_parameter_record(&frame).expect("typed legacy parameter");
    assert_eq!(parameter.source_ordinal, 256);
    assert_eq!(parameter.owner_record_index(), Some(54738));
    assert_eq!(parameter.expression_offset(), 84);
}

#[test]
fn a_compact_frame_with_ordinal_zero_keeps_the_compact_reading() {
    let frame = typed_frame(
        Form::Compact,
        &Fields {
            ordinal: 0,
            ..RADIUS
        },
    );
    assert_eq!(frame[11..30], [0; 19]);
    assert!(!legacy_reading(&frame));
    let parameter = parse_design_parameter_record(&frame).expect("typed compact parameter");
    assert_eq!(parameter.source_ordinal, 0);
    assert_eq!(parameter.owner_record_index(), Some(54738));
    assert_eq!(parameter.expression_offset(), 85);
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

/// A named change to a frame.
type Mutation = (&'static str, Box<dyn Fn(&mut Vec<u8>)>);

#[test]
fn a_typed_legacy_frame_refuses_each_field_outside_the_form() {
    let frame = typed_frame(Form::Legacy, &RADIUS);
    let trailer_at = 84 + 2 * "2.00 mm".len();
    let mutations: [Mutation; 9] = [
        ("zero run", Box::new(|frame| frame[24] = 1)),
        ("owner marker", Box::new(|frame| frame[29] = 2)),
        ("owner GUID length", Box::new(|frame| frame[38] = 35)),
        ("first owner flag", Box::new(|frame| frame[78] = 1)),
        ("second owner flag", Box::new(|frame| frame[79] = 1)),
        (
            "first trailer byte",
            Box::new(move |frame| frame[trailer_at] = 1),
        ),
        (
            "last trailer byte",
            Box::new(move |frame| frame[trailer_at + 4] = 1),
        ),
        (
            "byte before the scalar",
            Box::new(|frame| {
                let scalar_at = frame.len() - 60;
                frame.insert(scalar_at, 0);
            }),
        ),
        (
            "tail type",
            Box::new(|frame| {
                let guid_at = frame.len() - 38;
                frame[guid_at] = b'C';
            }),
        ),
    ];
    for (field, mutate) in mutations {
        let mut mutated = frame.clone();
        mutate(&mut mutated);
        assert!(
            parse_design_parameter_record(&mutated).is_none(),
            "{field} is outside the typed legacy form"
        );
    }
}

#[test]
fn a_typed_legacy_frame_states_no_document_kind_and_a_unit_of_at_most_64_code_units() {
    let document = typed_frame(
        Form::Legacy,
        &Fields {
            source_kind: "User Parameter",
            ..RADIUS
        },
    );
    assert!(!legacy_reading(&document));
    let longest = "m".repeat(64);
    let widest = typed_frame(
        Form::Legacy,
        &Fields {
            unit: &longest,
            ..RADIUS
        },
    );
    assert!(legacy_reading(&widest));
    let longer = "m".repeat(65);
    let too_wide = typed_frame(
        Form::Legacy,
        &Fields {
            unit: &longer,
            ..RADIUS
        },
    );
    assert!(!legacy_reading(&too_wide));
}

#[test]
fn a_spare_byte_after_the_tail_or_an_odd_gap_closes_neither_typed_form() {
    for form in [Form::Compact, Form::Legacy] {
        let frame = typed_frame(form, &RADIUS);
        let mut spare = frame.clone();
        spare.push(0);
        assert!(!compact_reading(&spare) && !legacy_reading(&spare));
        let mut odd_gap = frame;
        let scalar_at = odd_gap.len() - 60;
        odd_gap.insert(scalar_at, 0);
        assert!(!compact_reading(&odd_gap) && !legacy_reading(&odd_gap));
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

#[test]
fn the_plain_owner_and_document_compact_forms_close_no_typed_legacy_reading() {
    let document = typed_parameter_record(242, None, "User Parameter");
    assert!(compact_reading(&document) && !legacy_reading(&document));
    let owned = typed_parameter_record(537, Some(536), "AlongDistance");
    let mut plain = owned[..30].to_vec();
    plain.push(1);
    plain.extend_from_slice(&536u64.to_le_bytes());
    plain.extend_from_slice(&[0, 0]);
    plain.extend_from_slice(&owned[81..]);
    assert!(compact_reading(&plain) && !legacy_reading(&plain));
}
