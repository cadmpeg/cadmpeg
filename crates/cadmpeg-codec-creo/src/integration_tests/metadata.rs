// SPDX-License-Identifier: Apache-2.0
use super::decode;
use crate::loss::CreoLossCode;
use crate::test_support::build_prt;
use cadmpeg_ir::design::expr::{Expression, ExpressionDialect, Neutral, Node};
use cadmpeg_ir::design::parameter::{
    DesignParameter, ParameterDefinition, ParameterOwner, ParameterValue,
};
use cadmpeg_ir::design::units::{Quantity, Unit, UnitSymbol, ValueKind};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_test_support::EditableDecodeResult;

/// A part that holds only metadata has no native records, so this checks the
/// neutral model alone.
fn assert_valid(result: &EditableDecodeResult) {
    let validation =
        cadmpeg_check::validate::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(validation.is_ok(), "{validation:#?}");
}

fn basic(density: f64, flag: u8, unit: &[u8], material: &[u8]) -> Vec<u8> {
    let mut bytes =
        b"\xe0\x00Sld_BasicText\0\xe3\xe0\x00gen_mass_prop_data\0\xe3\xe0\x02density\0\xed"
            .to_vec();
    bytes.extend_from_slice(&density.to_be_bytes());
    bytes.extend_from_slice(b"\xe0\x05init_dens\0");
    bytes.push(flag);
    bytes.extend_from_slice(
        b"\xe0\x02rel_density\0\x18\xe0\x05init_rel_dens\0\x00\xe0\x0amat_name_ptr\0",
    );
    bytes.extend_from_slice(material);
    bytes.push(0);
    bytes.extend_from_slice(b"\xe0\x00unit_arr\0\xf8\x03\xf7\x08\xfb\xe2\xe0\x01type\0\x0b\xe0\x02factor\0\x0f\xe0\x0aname\0");
    bytes.extend_from_slice(unit);
    bytes.push(0);
    bytes.extend_from_slice(b"\xe0\x01unit_type\0\x00\xf7\x08\xe2\x0c\x0fKILOGRAM\0\x01\xe2\x0d\x0fSECS\0\x02\xe0\x00p_unit_info\0\xe1");
    bytes
}
fn neutral(kind: u8, value: &[u8], unit: &[u8]) -> Vec<u8> {
    let mut bytes = b"\xe0\x00attributes\0\xf4\x05\xf8\x01\xf7\x01\xfb\xe3\xe0\x0aname\0PART_NUMBER\0\xe0\x00value\0\xe2\xe0\x01type\0".to_vec();
    bytes.push(kind);
    bytes.extend_from_slice(match kind {
        0x32 => b"\xe0\x02value(d_val)\0",
        0x33 => b"\xe0\x0avalue(s_val)\0",
        _ => b"\xe0\x01value(i_val)\0",
    });
    bytes.extend_from_slice(value);
    bytes.extend_from_slice(
        b"\xe0\x01ref_id\0\xf1\xf6\xe0\x01ref_type\0\x02\xe0\x0aref_name\0\xe1\xe0\x0aunit\0",
    );
    bytes.extend_from_slice(unit);
    bytes.push(0);
    bytes.extend_from_slice(b"\xe0\x01designated\0\x01\xf1\xf7\x01");
    bytes
}
#[test]
fn density_uses_only_a_set_flag_and_known_stored_unit_names() {
    for (flag, unit, expected, assumed, unresolved) in [
        (1, &b"CM"[..], Some(0.002), true, false),
        (0, &b"CM"[..], None, false, false),
        (1, &b"custom"[..], None, false, true),
    ] {
        let decoded = decode(build_prt(
            "metadata",
            &[
                ("BasicText", basic(2.0, flag, unit, b"steel")),
                ("NeuPrtSld", neutral(0x33, b"item\0", b"")),
            ],
        ));
        assert_valid(&decoded);
        let material = decoded
            .ir()
            .model
            .physical_materials
            .first()
            .expect("named material");
        assert_eq!(material.name.as_deref(), Some("steel"));
        assert_eq!(
            material.density.map(cadmpeg_ir::scalar::PositiveReal::get),
            expected
        );
        assert!(decoded.ir().model.mass_properties.is_empty());
        let has = |code: CreoLossCode| {
            decoded
                .report()
                .losses
                .iter()
                .any(|loss| loss.code == code.kind())
        };
        assert_eq!(has(CreoLossCode::MetadataDensityFlagAssumed), assumed);
        assert_eq!(has(CreoLossCode::MetadataUnitUnresolved), unresolved);
        assert!(has(CreoLossCode::MetadataUnread));
    }
}
#[test]
fn system_material_and_undecoded_text_do_not_create_a_material_name() {
    for name in [&b"PTC_SYSTEM_MTRL_PROPS"[..], &b"\xff"[..]] {
        let decoded = decode(build_prt(
            "metadata",
            &[("BasicText", basic(0.0, 0, b"MM", name))],
        ));
        assert!(decoded.ir().model.physical_materials.is_empty());
        assert!(decoded.ir().model.mass_properties.is_empty());
        assert_eq!(
            decoded
                .report()
                .losses
                .iter()
                .any(|loss| loss.code == CreoLossCode::MetadataUnread.kind()),
            name == b"\xff"
        );
    }
}

#[test]
fn a_mass_record_gives_no_raw_attribute_and_a_stored_result_gives_one_note() {
    let calculated = |revision: u8, measure: u8| {
        let mut bytes =
            b"\xe0\x00Sld_BasicText\0\xe3\xe0\x00p_calc_obj_mp\0\xe3\xe0\x01revnum\0".to_vec();
        bytes.push(revision);
        bytes.extend_from_slice(b"\xe0\x00mass\0\xe2\xe0\x01attr\0\x00\xe0\x02value\0");
        bytes.push(measure);
        bytes.extend_from_slice(b"\xe0\x00volume\0\xe2\xf7\x05\x01\xf7\x06");
        bytes.push(measure);
        bytes.extend_from_slice(b"\xe0\x00unit_arr\0\xf8\x03\xf7\x08\xfb\xe2\xe0\x0aname\0MM\0\xe0\x01unit_type\0\x00\xf7\x08\xe2KILOGRAM\0\x01\xe2SECS\0\x02\xe0\x00p_unit_info\0\xe1");
        bytes
    };
    for (revision, measure, noted) in [(0xf6, 0x18, 0), (0x03, 0x18, 1), (0x03, 0x0f, 1)] {
        let decoded = decode(build_prt(
            "metadata",
            &[
                ("BasicText", calculated(revision, measure)),
                ("NeuPrtSld", neutral(0x33, b"item\0", b"")),
            ],
        ));
        assert_valid(&decoded);
        assert!(decoded.ir().model.mass_properties.is_empty());
        assert!(!decoded
            .ir()
            .model
            .attributes
            .iter()
            .any(|attribute| attribute.id.as_str().starts_with("creo:metadata:")));
        assert_eq!(notes(&decoded, CreoLossCode::MetadataUnread).len(), noted);
    }
}

/// The symbol sets of a `LargeText` section, written with a label at the first
/// use of a field and with its number at each later use.
struct Symbols {
    bytes: Vec<u8>,
    fields: Vec<&'static str>,
    older: bool,
}

struct Symbol<'a> {
    name: &'a str,
    class: i32,
    attributes: i32,
    kind: u8,
    value: &'a [u8],
    unit: Option<i32>,
    description: &'a [u8],
}

const TYPED: i32 = 0x0820;
const PROGRAM: i32 = 0x007a_d800;

fn text<'a>(name: &'a str, value: &'a [u8]) -> Symbol<'a> {
    Symbol {
        name,
        class: 39,
        attributes: TYPED,
        kind: 0x33,
        value,
        unit: None,
        description: b"\xe1",
    }
}

fn compact(value: Option<i32>) -> Vec<u8> {
    let Some(value) = value else {
        return vec![0xf6];
    };
    let mut bytes = if value < 0 { vec![0xf5] } else { Vec::new() };
    let [a, b, c, d] = value.unsigned_abs().to_be_bytes();
    match value.unsigned_abs() {
        0..=0x7f => bytes.push(d),
        0x80..=0x3fff => bytes.extend_from_slice(&[0x80 | c, d]),
        _ => bytes.extend_from_slice(&[0xeb, a, b, c, d]),
    }
    bytes
}

fn real(value: f64) -> Vec<u8> {
    let mut bytes = vec![0xed];
    bytes.extend_from_slice(&value.to_be_bytes());
    bytes
}

impl Symbols {
    fn new(older: bool, sets: u8) -> Self {
        let mut symbols = Self {
            bytes: Vec::new(),
            fields: Vec::new(),
            older,
        };
        symbols.put(0, "Sld_LargeText", b"\xe3");
        if older {
            symbols.put(0, "relsymdata", b"\xe3");
            symbols.array("relsym_set_arr", sets);
        } else {
            symbols.put(0, "rsd_main_tbl", b"\xe3");
            symbols.put(1, "size", &[sets]);
        }
        symbols
    }

    fn put(&mut self, kind: u8, name: &'static str, payload: &[u8]) {
        if let Some(index) = self.fields.iter().position(|field| *field == name) {
            self.bytes
                .extend_from_slice(&[0xf7, u8::try_from(index + 1).unwrap()]);
        } else {
            self.fields.push(name);
            self.bytes.extend_from_slice(&[0xe0, kind]);
            self.bytes.extend_from_slice(name.as_bytes());
            self.bytes.push(0);
        }
        self.bytes.extend_from_slice(payload);
    }

    fn array(&mut self, name: &'static str, count: u8) {
        let index = self
            .fields
            .iter()
            .position(|field| *field == name)
            .unwrap_or(self.fields.len());
        let number = u8::try_from(index + 1).unwrap();
        self.put(0, name, &[0xf8, count, 0xf7, number, 0xfb]);
    }

    fn set(&mut self, owner: Option<i32>, kind: i32, table: &'static str, rows: &[Symbol<'_>]) {
        let container = if self.older {
            "relsym_set_arr"
        } else {
            "p_set"
        };
        self.put(0, container, b"\xe3");
        self.put(1, "id", &compact(owner));
        self.put(1, "set_type", &compact(Some(kind)));
        self.put(10, "set_name", b"\xe1");
        self.put(1, "ui_order_fixed", b"\0");
        self.array(table, u8::try_from(rows.len()).unwrap());
        for row in rows {
            self.row(table, row);
        }
    }

    fn row(&mut self, table: &'static str, row: &Symbol<'_>) {
        let (kind, value) = match row.kind {
            0x32 => (2, "value(d_val)"),
            0x33 => (10, "value(s_val)"),
            0x34 => (1, "value(i_val)"),
            0x35 => (5, "value(l_val)"),
            _ => (0, "value(NO_val)"),
        };
        self.put(0, table, b"\xe3");
        let mut name = row.name.as_bytes().to_vec();
        name.push(0);
        self.put(10, "name", &name);
        self.put(1, "sym_class", &compact(Some(row.class)));
        self.put(1, "attr", &compact(Some(row.attributes)));
        self.put(0, "value", b"\xe3");
        self.put(1, "type", &[row.kind]);
        self.put(kind, value, row.value);
        self.put(0, "bak_val", b"\xe1");
        self.put(10, "description", row.description);
        if row.unit.is_some() {
            self.put(0, "sym_rstr", b"\xe3");
            self.put(1, "unit_id", &compact(row.unit));
        } else {
            self.put(0, "sym_rstr", b"\xe1");
        }
        self.put(0, "sym_bak_rstr", b"\xe1");
    }

    fn relation(&mut self, owner: Option<i32>, kind: i32, slot: u8) {
        self.put(0, "relset_code_tree", b"\xe3");
        self.put(1, "own_id", &compact(owner));
        self.put(1, "own_type", &compact(Some(kind)));
        self.put(1, "sym_id", &[slot]);
        self.put(0, "relset_bak_code_tree", b"\xe1");
    }

    fn finish(mut self) -> Vec<u8> {
        let end = if self.older {
            "restrict_table"
        } else {
            "rsd_shared_tbl"
        };
        self.put(0, end, b"\xe1");
        self.bytes
    }
}

fn symbols(older: bool, rows: &[Symbol<'_>]) -> EditableDecodeResult {
    let mut table = Symbols::new(older, 1);
    table.set(None, 2, "symtbl", rows);
    decode_symbols(table)
}

fn decode_symbols(table: Symbols) -> EditableDecodeResult {
    decode(build_prt(
        "metadata",
        &[
            ("LargeText", table.finish()),
            ("MdlStatus", b"Future Feature id 40\0".to_vec()),
            ("NeuPrtSld", neutral(0x33, b"item\0", b"")),
        ],
    ))
}

fn stored_parameters(decoded: &EditableDecodeResult) -> Vec<&DesignParameter> {
    decoded
        .ir()
        .design
        .parameters
        .iter()
        .filter(|parameter| {
            parameter
                .id
                .as_str()
                .starts_with("creo:metadata:parameter#")
        })
        .collect()
}

fn names(decoded: &EditableDecodeResult) -> Vec<&str> {
    stored_parameters(decoded)
        .into_iter()
        .filter_map(|parameter| Some(parameter.name.as_ref()?.as_str()))
        .collect()
}

fn notes(decoded: &EditableDecodeResult, code: CreoLossCode) -> Vec<&LossNote> {
    decoded
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == code.kind())
        .collect()
}

fn number(value: f64) -> Option<ParameterValue> {
    FiniteReal::new(value).map(ParameterValue::Number)
}

fn literal(node: Option<Node<cadmpeg_ir::design::dimension::ParameterRef>>) -> ParameterDefinition {
    ParameterDefinition::Expression(Expression::Neutral(Neutral(node.expect("finite literal"))))
}

#[test]
fn part_symbols_are_design_parameters_at_their_stored_places() {
    for older in [false, true] {
        let decoded = symbols(
            older,
            &[
                text("PART_NUMBER", b"A-100\0"),
                Symbol {
                    kind: 0x34,
                    ..text("COUNT", b"\xf5\x07")
                },
                Symbol {
                    kind: 0x35,
                    ..text("RELEASED", b"\x01")
                },
                Symbol {
                    kind: 0x32,
                    ..text("RATIO", &real(-2.5))
                },
                Symbol {
                    kind: 0x3a,
                    ..text("LATER", b"\xe2")
                },
            ],
        );
        assert_valid(&decoded);
        let found = stored_parameters(&decoded)
            .into_iter()
            .map(|parameter| {
                assert_eq!(parameter.owner, None);
                assert_eq!(parameter.unit, None);
                (
                    parameter.name.as_ref().unwrap().as_str(),
                    parameter.position,
                    parameter.kind.clone(),
                    parameter.value.clone(),
                    parameter.definition.clone(),
                )
            })
            .collect::<Vec<_>>();
        assert_eq!(
            found,
            [
                (
                    "PART_NUMBER",
                    Some(0),
                    Some(ValueKind::Text),
                    Some(ParameterValue::Text("A-100".into())),
                    literal(Some(Node::Text("A-100".into()))),
                ),
                (
                    "COUNT",
                    Some(1),
                    Some(ValueKind::Integer),
                    Some(ParameterValue::Integer(-7)),
                    literal(Node::literal(-7.0, Unit::default())),
                ),
                (
                    "RELEASED",
                    Some(2),
                    Some(ValueKind::Boolean),
                    Some(ParameterValue::Boolean(true)),
                    literal(Some(Node::Boolean(true))),
                ),
                (
                    "RATIO",
                    Some(3),
                    Some(ValueKind::Quantity(Quantity::REAL)),
                    number(-2.5),
                    literal(Node::literal(-2.5, Unit::default())),
                ),
                ("LATER", Some(4), None, None, ParameterDefinition::Unset),
            ]
        );
        assert!(notes(&decoded, CreoLossCode::MetadataParameterOriginAssumed).is_empty());
        assert!(notes(&decoded, CreoLossCode::MetadataParameterUnitAssumed).is_empty());
    }
}

#[test]
fn a_program_symbol_is_told_by_its_table_class_or_attribute_and_not_by_its_name() {
    let mut table = Symbols::new(false, 2);
    table.set(
        None,
        2,
        "symtbl",
        &[
            text("PTC_NOTED_BY_HAND", b"kept\0"),
            Symbol {
                attributes: PROGRAM,
                ..text("CHECKED", b"no\0")
            },
            Symbol {
                class: 60,
                ..text("SOURCE", b"no\0")
            },
        ],
    );
    table.set(None, 2, "alt_symtbl", &[text("COMMON", b"no\0")]);
    let decoded = decode_symbols(table);
    assert_valid(&decoded);
    assert_eq!(names(&decoded), ["PTC_NOTED_BY_HAND"]);
    assert_eq!(
        notes(&decoded, CreoLossCode::MetadataParameterOriginAssumed).len(),
        1
    );
}

#[test]
fn a_symbol_with_no_name_or_a_repeated_name_is_no_parameter() {
    let decoded = symbols(
        false,
        &[
            text("", b"orphan\0"),
            text("", b"\0"),
            text("REVISION", b"D\0"),
            text("REVISION", b"E\0"),
        ],
    );
    assert_valid(&decoded);
    assert_eq!(names(&decoded), ["REVISION"]);
    assert_eq!(
        stored_parameters(&decoded)[0].value,
        Some(ParameterValue::Text("D".into()))
    );
    assert_eq!(notes(&decoded, CreoLossCode::MetadataUnread).len(), 2);
}

#[test]
fn a_feature_symbol_keeps_its_feature_and_needs_one_that_the_model_holds() {
    let mut table = Symbols::new(false, 3);
    for owner in [Some(40), Some(77), None] {
        table.set(
            owner,
            3,
            "symtbl",
            &[Symbol {
                attributes: PROGRAM,
                ..text("THREAD_SERIES", b"ISO\0")
            }],
        );
    }
    let decoded = decode_symbols(table);
    assert_valid(&decoded);
    let [parameter] = stored_parameters(&decoded)[..] else {
        panic!("one owned parameter");
    };
    assert!(matches!(
        &parameter.owner,
        Some(ParameterOwner::Feature(feature)) if feature.as_str() == "creo:model:feature#40"
    ));
    assert_eq!(parameter.position, None);
    assert_eq!(notes(&decoded, CreoLossCode::MetadataUnread).len(), 2);
}

#[test]
fn unit_identifiers_convert_only_the_inch_and_the_millimetre() {
    for (identifier, symbol, scale) in [(0, UnitSymbol::In, 25.4), (8, UnitSymbol::Mm, 1.0)] {
        let decoded = symbols(
            false,
            &[Symbol {
                kind: 0x32,
                unit: Some(identifier),
                ..text("PITCH", &real(1.25))
            }],
        );
        assert_valid(&decoded);
        let parameter = stored_parameters(&decoded)[0];
        assert_eq!(parameter.kind, Some(ValueKind::Quantity(Quantity::LENGTH)));
        assert_eq!(parameter.unit, Some(symbol.into()));
        assert_eq!(parameter.value, number(1.25 * scale));
        assert_eq!(
            parameter.definition,
            literal(Node::literal(1.25, symbol.into()))
        );
        assert_eq!(
            notes(&decoded, CreoLossCode::MetadataParameterUnitAssumed).len(),
            1
        );
        assert!(notes(&decoded, CreoLossCode::MetadataUnitUnresolved).is_empty());
    }
    let decoded = symbols(
        false,
        &[Symbol {
            kind: 0x32,
            unit: Some(64),
            ..text("SIZE", &real(1.25))
        }],
    );
    assert_valid(&decoded);
    let parameter = stored_parameters(&decoded)[0];
    assert_eq!((&parameter.kind, &parameter.unit), (&None, &None));
    assert_eq!(parameter.value, number(1.25));
    assert_eq!(
        parameter.definition,
        ParameterDefinition::Expression(Expression::unread(ExpressionDialect::Creo))
    );
    assert_eq!(
        notes(&decoded, CreoLossCode::MetadataUnitUnresolved).len(),
        1
    );
    assert!(notes(&decoded, CreoLossCode::MetadataParameterUnitAssumed).is_empty());
}

#[test]
fn a_symbol_that_a_relation_names_is_not_a_typed_literal() {
    for (kind, slot, literals) in [(2, 1, [true, false]), (8, 1, [true, true])] {
        let mut table = Symbols::new(true, 1);
        let value = real(2.0);
        let rows = ["WIDTH", "ARC"].map(|name| Symbol {
            kind: 0x32,
            ..text(name, &value)
        });
        table.set(None, 2, "symtbl", &rows);
        table.relation(None, kind, slot);
        let decoded = decode_symbols(table);
        assert_valid(&decoded);
        let parameters = stored_parameters(&decoded);
        assert_eq!(
            parameters
                .iter()
                .map(|parameter| matches!(
                    parameter.definition,
                    ParameterDefinition::Expression(Expression::Neutral(_))
                ))
                .collect::<Vec<_>>(),
            literals
        );
        assert!(parameters
            .iter()
            .all(|parameter| parameter.value == number(2.0)));
    }
}

#[test]
fn text_that_does_not_decode_leaves_a_parameter_without_a_value() {
    let decoded = symbols(false, &[text("NOTE", b"\xff\xfe\0")]);
    assert_valid(&decoded);
    let parameter = stored_parameters(&decoded)[0];
    assert_eq!(parameter.kind, Some(ValueKind::Text));
    assert_eq!(parameter.value, None);
    assert_eq!(notes(&decoded, CreoLossCode::MetadataUnread).len(), 1);
}

#[test]
fn a_description_that_does_not_decode_is_reported_and_an_empty_one_is_not() {
    for (description, comment, noted) in [
        (&b"Outer width\0"[..], Some("Outer width"), 0),
        (b"\0", None, 0),
        (b"\xe1", None, 0),
        (b"\xff\xfe\0", None, 1),
    ] {
        let decoded = symbols(
            false,
            &[Symbol {
                description,
                ..text("WIDTH", b"40\0")
            }],
        );
        assert_valid(&decoded);
        let found = stored_parameters(&decoded);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].comment.as_deref(), comment);
        assert_eq!(found[0].value, Some(ParameterValue::Text("40".into())));
        assert_eq!(notes(&decoded, CreoLossCode::MetadataUnread).len(), noted);
    }
}

#[test]
fn several_symbol_sets_of_the_part_state_no_common_order() {
    let mut table = Symbols::new(false, 2);
    table.set(None, 2, "symtbl", &[text("FIRST", b"1\0")]);
    table.set(None, 2, "symtbl", &[text("SECOND", b"2\0")]);
    let decoded = decode_symbols(table);
    assert_valid(&decoded);
    assert_eq!(names(&decoded), ["FIRST", "SECOND"]);
    assert!(stored_parameters(&decoded)
        .iter()
        .all(|parameter| parameter.position.is_none()));
    assert_eq!(notes(&decoded, CreoLossCode::MetadataUnread).len(), 1);
}

#[test]
fn incomplete_symbol_sets_use_the_neutral_table() {
    let mut table = Symbols::new(false, 2);
    table.set(None, 2, "symtbl", &[text("REVISION", b"D\0")]);
    let decoded = decode(build_prt(
        "metadata",
        &[
            ("LargeText", table.finish()),
            ("NeuPrtSld", neutral(0x33, b"item\0", b"")),
        ],
    ));
    assert_valid(&decoded);
    assert_eq!(names(&decoded), ["PART_NUMBER"]);
    assert_eq!(notes(&decoded, CreoLossCode::MetadataUnread).len(), 1);
}

#[test]
fn neutral_rows_are_parameters_and_a_number_needs_a_known_unit_name() {
    for (unit, kind, value, unresolved) in [
        (
            &b"MM"[..],
            Some(ValueKind::Quantity(Quantity::LENGTH)),
            2.0,
            false,
        ),
        (
            b"INCH",
            Some(ValueKind::Quantity(Quantity::LENGTH)),
            50.8,
            false,
        ),
        (b"custom", None, 2.0, true),
        (b"", None, 2.0, true),
    ] {
        let decoded = decode(build_prt(
            "metadata",
            &[("NeuPrtSld", neutral(0x32, &real(2.0), unit))],
        ));
        assert_valid(&decoded);
        let parameter = stored_parameters(&decoded)[0];
        assert_eq!(parameter.kind, kind);
        assert_eq!(parameter.value, number(value));
        assert_eq!(
            !notes(&decoded, CreoLossCode::MetadataUnitUnresolved).is_empty(),
            unresolved
        );
    }
    let decoded = decode(build_prt(
        "metadata",
        &[("NeuPrtSld", neutral(0x34, b"\xf5\x07", b""))],
    ));
    assert_valid(&decoded);
    assert_eq!(
        stored_parameters(&decoded)[0].value,
        Some(ParameterValue::Integer(-7))
    );
    let mut broken = neutral(0x33, b"item\0", b"");
    broken.pop();
    let decoded = decode(build_prt("metadata", &[("NeuPrtSld", broken)]));
    assert!(stored_parameters(&decoded).is_empty());
    assert!(!notes(&decoded, CreoLossCode::MetadataUnread).is_empty());
}

pub(super) fn nist_ctc_01_states_the_parameters_of_its_author(decoded: &EditableDecodeResult) {
    let found = stored_parameters(decoded)
        .into_iter()
        .map(|parameter| {
            assert_eq!(parameter.owner, None);
            let Some(ParameterValue::Text(value)) = &parameter.value else {
                panic!("a text parameter: {parameter:#?}");
            };
            (
                parameter.name.as_ref().unwrap().as_str(),
                parameter.position,
                value.as_str(),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        found,
        [
            ("PART_NUMBER", Some(4), "NIST PMI CTC 01 ASME1"),
            ("REVISION", Some(5), "D"),
            (
                "DESCRIPTION",
                Some(6),
                "NIST PMI test model downloaded from http://go.usa.gov/mGVm"
            ),
        ]
    );
}

#[test]
fn an_incomplete_unit_record_does_not_enable_a_density_conversion() {
    let mut bytes = basic(2.0, 1, b"MM", b"steel");
    let marker = b"\xe0\x00p_unit_info\0";
    let end = bytes
        .windows(marker.len())
        .position(|window| window == marker)
        .unwrap();
    bytes.truncate(end);
    let decoded = decode(build_prt("metadata", &[("BasicText", bytes)]));
    assert_eq!(
        decoded
            .ir()
            .model
            .physical_materials
            .first()
            .unwrap()
            .density,
        None
    );
    assert!(!decoded
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == CreoLossCode::MetadataDensityFlagAssumed.kind()));
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == CreoLossCode::MetadataUnread.kind()));
}

#[test]
fn only_a_complete_unit_array_sets_mass_and_time_units() {
    use cadmpeg_ir::design::units::UnitSymbol;
    for complete in [true, false] {
        let mut bytes = basic(2.0, 1, b"CM", b"steel");
        if !complete {
            let marker = b"\xe0\x00p_unit_info\0";
            let end = bytes
                .windows(marker.len())
                .position(|window| window == marker)
                .unwrap();
            bytes.truncate(end);
        }
        let decoded = decode(build_prt("metadata", &[("BasicText", bytes)]));
        assert_valid(&decoded);
        let units = decoded
            .ir()
            .model
            .product_definitions
            .iter()
            .find_map(|definition| definition.units.as_ref());
        assert_eq!(
            units.and_then(|units| units.mass),
            complete.then_some(UnitSymbol::Kg)
        );
        assert_eq!(
            units.and_then(|units| units.time),
            complete.then_some(UnitSymbol::S)
        );
    }
}

#[test]
fn an_unread_root_reports_loss_and_a_read_root_keeps_its_material() {
    for readable in [true, false] {
        let bytes = if readable {
            basic(0.0, 0, b"MM", b"steel")
        } else {
            b"unread".to_vec()
        };
        let decoded = decode(build_prt("metadata", &[("BasicText", bytes)]));
        assert_valid(&decoded);
        assert_eq!(
            decoded.ir().model.physical_materials.len(),
            usize::from(readable)
        );
        assert!(!notes(&decoded, CreoLossCode::MetadataUnread).is_empty());
    }
}

#[test]
fn a_material_name_must_contain_a_non_space_character() {
    for (name, accepted) in [(&b"steel"[..], true), (&b" \t"[..], false)] {
        let decoded = decode(build_prt(
            "metadata",
            &[("BasicText", basic(0.0, 0, b"MM", name))],
        ));
        assert_valid(&decoded);
        assert_eq!(
            decoded.ir().model.physical_materials.len(),
            usize::from(accepted)
        );
        assert!(!notes(&decoded, CreoLossCode::MetadataUnread).is_empty());
    }
}

#[test]
fn unrelated_density_and_value_fields_do_not_replace_part_density_or_state_a_mass_result() {
    for unrelated in [false, true] {
        let mut bytes = basic(2.0, 1, b"MM", b"steel");
        if unrelated {
            let marker = b"\xe0\x00unit_arr\0";
            let start = bytes
                .windows(marker.len())
                .position(|window| window == marker)
                .unwrap();
            bytes.splice(
                start..start,
                b"\xe0\x00other\0\xe3\xe0\x02density\0\x0f\xe0\x02value\0\x0f"
                    .iter()
                    .copied(),
            );
            // The three added fields move the unit array from field 8 to field 11.
            for at in start..bytes.len() - 1 {
                if bytes[at..at + 2] == [0xf7, 0x08] {
                    bytes[at + 1] = 0x0b;
                }
            }
        }
        let decoded = decode(build_prt("metadata", &[("BasicText", bytes)]));
        assert_valid(&decoded);
        assert_eq!(
            decoded
                .ir()
                .model
                .physical_materials
                .first()
                .unwrap()
                .density
                .map(cadmpeg_ir::scalar::PositiveReal::get),
            Some(2.0)
        );
        assert_eq!(notes(&decoded, CreoLossCode::MetadataUnread).len(), 1);
    }
}

#[test]
fn a_unit_row_does_not_reuse_the_previous_rows_name() {
    for named in [true, false] {
        let mut bytes = b"\xe0\x00Sld_BasicText\0\xe3\xe0\x00unit_arr\0\xf8\x03\xf7\x02\xfb\xe2\xe0\x0aname\0MM\0\xe0\x01unit_type\0\x00\xf7\x02\xe2".to_vec();
        bytes.extend_from_slice(if named { b"KILOGRAM\0" } else { b"\xf7\x04" });
        bytes.extend_from_slice(b"\x01\xf7\x02\xe2\xf7\x03SECS\0\x02\xe0\x00p_unit_info\0\xe1");
        let decoded = decode(build_prt("metadata", &[("BasicText", bytes)]));
        assert_valid(&decoded);
        assert_eq!(
            notes(&decoded, CreoLossCode::MetadataUnitUnresolved).is_empty(),
            named
        );
    }
}
