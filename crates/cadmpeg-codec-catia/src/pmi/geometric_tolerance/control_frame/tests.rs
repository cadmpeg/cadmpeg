// SPDX-License-Identifier: Apache-2.0
//! Statements of synthetic control frames (`catia.md` §7.3.1).

use cadmpeg_ir::pmi::{PmiQuantity, PmiValue};
use cadmpeg_ir::scalar::PositiveLength;

use super::*;
use crate::native::CatiaNative;
use crate::test_support::test_feature_tree::{named_stream, NamedEntity, Property};
use crate::test_support::with_service_context;

const FRAME: u8 = 40;

/// The link of an annotation to the control frame `entity`.
pub(in crate::pmi::geometric_tolerance) fn link(entity: u32) -> Vec<u8> {
    let mut link = vec![0x11, 0x03];
    link.extend([0x5a; 16]);
    link.extend([7, 0, 0, 0, 5, 0, 9]);
    link.extend(entity.to_le_bytes());
    link.extend(b"\x05CATIA\x41\x0c");
    link.extend([0; 14]);
    link
}

/// The formatted text of `parts`. A part in angle brackets is a symbol.
fn text(parts: &[&str]) -> &'static str {
    let mut text = String::from("{");
    for part in parts {
        let symbol = if part.starts_with('<') { r"\symb " } else { "" };
        text.extend([r"{\ql\f1 ", symbol, part, "}"]);
    }
    text.push('}');
    text.leak()
}

fn frame(rows: &[&[&[&str]]]) -> NamedEntity {
    let counts = rows.iter().map(|row| u8::try_from(row.len()).unwrap());
    let cells = rows.iter().flat_map(|row| row.iter());
    NamedEntity::new(FRAME, "DftGDT")
        .property("BoxNumber", Property::Integers(counts.collect()))
        .property(
            "StringList",
            Property::Texts(cells.map(|cell| text(cell)).collect()),
        )
}

fn leader(entity_id: u8, owner: u8) -> NamedEntity {
    NamedEntity::new(entity_id, "DrwLeader").owned_by(owner)
}

/// What the drawing `records` display in the frame of an annotation.
fn read<T>(records: &[NamedEntity], of: impl FnOnce(Option<ControlFrame<'_>>) -> T) -> T {
    let drawing = named_stream(records);
    let native = CatiaNative::decode(&drawing);
    let named = NamedRecords::new(&drawing, &native);
    with_service_context(|ctx| {
        let frames = ControlFrames::new(&named);
        of(frames
            .linked(ctx, &link(FRAME.into()))
            .expect("the service profile admits the frame"))
    })
}

fn magnitude(value: f64) -> PmiMagnitude {
    PmiMagnitude::new(PmiValue::new(value, PmiQuantity::Length).unwrap()).unwrap()
}

fn row<'r>(value: f64, datums: &[&[&'r str]]) -> Row<'r> {
    Row {
        magnitude: magnitude(value),
        datums: datums.iter().map(|labels| labels.to_vec()).collect(),
        conditions: None,
        lengths: Lengths::default(),
    }
}

/// The statement of a tolerance of `value` millimetres that `cell` displays.
fn tolerance(value: f64, cell: &[&str]) -> Option<Statement> {
    tolerance_with(value, Lengths::default(), cell)
}

/// The statement of a tolerance of `value` millimetres that also states
/// `lengths`.
fn tolerance_with(value: f64, lengths: Lengths, cell: &[&str]) -> Option<Statement> {
    read(&[frame(&[&[cell]])], |frame| {
        let stated = Row {
            lengths,
            ..row(value, &[])
        };
        frame?.statement(0, &stated)
    })
}

#[test]
fn a_tolerance_box_states_its_zone_and_its_modifiers_in_order() {
    let statement = tolerance(
        0.762,
        &["<DIAMETER>", ".030", "<LEASTMATERIAL>", " ", "<FREESTATE>"],
    )
    .expect("a statement");
    assert_eq!(
        statement.modifiers,
        [
            ToleranceModifier::LeastMaterialRequirement,
            ToleranceModifier::FreeState
        ]
    );
    let forms = statement.zones.iter().map(|zone| zone.form.clone());
    assert_eq!(
        forms.collect::<Vec<_>>(),
        [ToleranceZoneForm::CylindricalOrCircular]
    );
    let spherical = tolerance(0.5, &["S", "<DIAMETER>", "0.5"]).expect("a statement");
    assert_eq!(spherical.zones[0].form, ToleranceZoneForm::Spherical);
    let plain = tolerance(0.5, &["0.5", "<TANGENTPLANE>"]).expect("a statement");
    assert_eq!(plain.modifiers, [ToleranceModifier::TangentPlane]);
    assert!(plain.zones.is_empty());
}

#[test]
fn a_formatted_text_is_a_list_of_runs_after_its_tables() {
    let text = concat!(
        r"{{\fonttbl{\f1 Font;}{\f2 Other;}}{\colortbl\red0\green0;}",
        r"{\ql\fs3500\f1\cf-2\expnd20000 \symb __<DIAMETER>__SYM1.font}",
        r"{\ql\f2 1 A}}"
    );
    assert_eq!(
        runs(text).expect("runs"),
        [Run::Symbol("DIAMETER"), Run::Text("1 A".to_owned())]
    );
    assert_eq!(runs(""), Some(vec![]));
    for unknown in [
        "1",
        "{1}",
        r"{{\ql\f1 1}",
        r"{{\b\f1 1}}",
        r"{{\ql\f1 1\par 2}}",
        r"{{\ql\f1 \symb DIAMETER}}",
        r"{{\ql\f1 \symb <DIAMETER>2}}",
    ] {
        assert_eq!(runs(unknown), None, "{unknown}");
    }
}

#[test]
fn an_unknown_part_of_a_tolerance_box_has_no_statement() {
    for cell in [
        &["0.5", "<UNKNOWN>"][..],
        &["0.5", "MAX"],
        &["<DIAMETER>"],
        &["<MAXMATERIAL>", "0.5"],
        &["0.5", "<MAXMATERIAL>", "<MAXMATERIAL>"],
        &["0.5", "<MAXMATERIAL>", "0.2"],
        &["0.5", "<Unequally>"],
        &["0.5.1"],
        &["0.5/"],
        &["0.5", r"\unknown <ST>"],
        &[],
    ] {
        assert_eq!(tolerance(0.5, cell), None, "{cell:?}");
    }
}

#[test]
fn a_projection_has_the_stored_length_that_the_display_shows() {
    let projected = |value, stored: Option<f64>, cell: &[&str]| {
        let lengths = Lengths {
            projection: stored.and_then(PositiveLength::new),
            ..Lengths::default()
        };
        match tolerance_with(value, lengths, cell)?.modifiers[..] {
            [ToleranceModifier::ProjectedZone { length }] => length.map(PositiveLength::get),
            _ => None,
        }
    };
    let cell = &[".050", "<PROJTOLZONE>", ".260"];
    assert_eq!(projected(1.27, Some(6.604), cell), Some(6.604));
    assert_eq!(projected(0.05, Some(0.26), cell), Some(0.26));
    // The display rounds both lengths.
    let rounded = &[".003", "<PROJTOLZONE>", ".26"];
    assert_eq!(projected(0.08, Some(6.604), rounded), Some(6.604));
    // The numbers have two units, no known unit, or no stored length.
    assert_eq!(projected(1.27, Some(0.26), cell), None);
    assert_eq!(projected(0.5, Some(2.6), cell), None);
    assert_eq!(projected(1.27, None, cell), None);
    // A stored length that the display does not show is not in use.
    assert!(tolerance_with(
        1.27,
        Lengths {
            projection: PositiveLength::new(6.604),
            ..Lengths::default()
        },
        &[".050"]
    )
    .is_some_and(|statement| statement.modifiers.is_empty()));
}

#[test]
fn the_display_must_show_the_magnitude_in_a_known_unit() {
    for (value, shown) in [(0.5, true), (12.7, true), (5.0, false), (0.0, false)] {
        assert_eq!(tolerance(value, &["0.50"]).is_some(), shown, "{value}");
    }
    assert!(tolerance(0.0, &["0", "<MAXMATERIAL>"]).is_some());
}

#[test]
fn a_unit_basis_has_the_stored_sizes_and_the_displayed_shape() {
    let length = |value| PmiValue::new(value, PmiQuantity::Length).unwrap();
    let basis = |area, second: Option<f64>| UnitBasis {
        size: length(6.35),
        area,
        second: second.map(length),
    };
    let line = basis(None, None);
    let circle = basis(Some(DefinedAreaUnit::Circular), None);
    let rectangle = basis(Some(DefinedAreaUnit::Rectangular), Some(12.7));
    let cells = [
        (line, &[".005/.250"][..]),
        (circle, &[".005/", "<DIAMETER>", ".250"]),
        (rectangle.clone(), &[".005/.250X.500"]),
    ];
    let unit = |unit, cell: &[&str]| {
        let lengths = Lengths {
            unit,
            ..Lengths::default()
        };
        tolerance_with(0.127, lengths, cell)?.unit
    };
    for (stored, _) in &cells {
        for (displayed, cell) in &cells {
            let expected = (stored == displayed).then(|| stored.clone());
            assert_eq!(
                unit(Some(stored.clone()), cell),
                expected,
                "{stored:?} {cell:?}"
            );
        }
        assert_eq!(unit(Some(stored.clone()), &[".005"]), None);
    }
    assert_eq!(unit(None, &[".005/.250"]), None);
    assert_eq!(unit(Some(rectangle), &[".005/.500X.250"]), None);
}

#[test]
fn an_unequally_disposed_zone_has_the_stored_displacement() {
    let displaced = |stored: Option<f64>, cell: &[&str]| {
        let lengths = Lengths {
            displacement: stored.and_then(Length::new),
            ..Lengths::default()
        };
        let statement = tolerance_with(2.5, lengths, cell)?;
        assert!(statement.modifiers.is_empty());
        statement.displacement.map(Length::get)
    };
    assert_eq!(
        displaced(Some(0.0), &["2.5", "<Unequally>", "0"]),
        Some(0.0)
    );
    assert_eq!(
        displaced(Some(0.8), &["2.5", "<Unequally>", "0.8"]),
        Some(0.8)
    );
    assert_eq!(displaced(Some(0.8), &["2.5", "<Unequally>", "0.5"]), None);
    assert_eq!(displaced(None, &["2.5", "<Unequally>", "0.8"]), None);
    assert_eq!(displaced(Some(0.8), &["2.5"]), None);
}

#[test]
fn a_datum_box_must_display_the_datums_of_the_source() {
    let cells: &[&[&str]] = &[
        &["0.5"],
        &["A"],
        &["H", "<MAXMATERIAL>", "-J", "<FREESTATE>"],
    ];
    read(&[frame(&[cells])], |frame| {
        let frame = frame.expect("a frame");
        let statement = frame.statement(0, &row(0.5, &[&["A"], &["H", "J"]]));
        assert_eq!(
            statement.expect("a statement").datums,
            [
                vec![],
                vec![DatumModifier::MaximumMaterialRequirement],
                vec![DatumModifier::FreeState]
            ]
        );
        for datums in [
            &[&["A"][..]][..],
            &[&["A"], &["H"], &["J"]],
            &[&["A"], &["J", "H"]],
            &[&["B"], &["H", "J"]],
        ] {
            assert_eq!(frame.statement(0, &row(0.5, datums)), None);
        }
        assert_eq!(frame.statement(1, &row(0.5, &[])), None);
    });
    let unknown: &[&[&str]] = &[&["0.5"], &["A", "<TANGENTPLANE>"]];
    read(&[frame(&[unknown])], |frame| {
        let statement = frame
            .expect("a frame")
            .statement(0, &row(0.5, &[&["A"][..]]));
        assert_eq!(statement, None);
    });
}

#[test]
fn the_display_must_agree_with_the_stored_conditions() {
    const MAXIMUM: u32 = 0x0900_0000;
    let states = |cell: &[&str], conditions: Option<Conditions>| {
        let conditions = conditions.expect("known conditions");
        read(&[frame(&[&[cell]])], |frame| {
            let stated = Row {
                conditions: Some(conditions),
                ..row(0.5, &[])
            };
            frame.expect("a frame").statement(0, &stated).is_some()
        })
    };
    let maximum = &["0.5", "<MAXMATERIAL>"];
    assert!(states(maximum, Conditions::new(MAXIMUM, 1, None)));
    assert!(states(maximum, Conditions::new(MAXIMUM, 1, Some(0))));
    assert!(!states(maximum, Conditions::new(0x0a00_0000, 1, None)));
    assert!(!states(maximum, Conditions::new(0x0800_0000, 1, None)));
    assert!(!states(maximum, Conditions::new(MAXIMUM, 0, None)));
    assert!(!states(maximum, Conditions::new(MAXIMUM, 1, Some(1))));
    assert!(states(
        &["0.5", "<FREESTATE>", "<TANGENTPLANE>"],
        Conditions::new(0, 0, Some(1))
    ));
    assert!(!states(&["0.5"], Conditions::new(MAXIMUM, 1, None)));
    for unknown in [
        Conditions::new(0x0b00_0000, 1, None),
        Conditions::new(0, 2, None),
        Conditions::new(0, 1, Some(2)),
    ] {
        assert!(unknown.is_none());
    }
}

#[test]
fn a_tail_symbol_of_a_leader_applies_the_tolerance_all_around() {
    let all_around = |leaders: Vec<NamedEntity>| {
        let mut records = vec![frame(&[&[&["0.5"]]])];
        records.extend(leaders);
        read(&records, |frame| {
            let frame = frame.expect("a frame");
            let statement = frame.statement(0, &row(0.5, &[])).expect("a statement");
            (statement.modifiers, frame.unread)
        })
    };
    let tail =
        |leader: NamedEntity, symbol| leader.property("SymbolTypeTail", Property::Integer(symbol));
    let stated = vec![ToleranceModifier::AllAround];
    assert_eq!(
        all_around(vec![leader(41, FRAME), tail(leader(42, FRAME), 1)]),
        (stated, false)
    );
    assert_eq!(all_around(vec![leader(41, FRAME)]), (vec![], false));
    assert_eq!(all_around(vec![tail(leader(41, 39), 1)]), (vec![], false));
    assert_eq!(all_around(vec![tail(leader(41, FRAME), 2)]), (vec![], true));
}

#[test]
fn a_text_beside_a_frame_is_a_note_or_a_separate_requirement() {
    let beside = |upper: &'static str, lower: &'static str| {
        let frame = frame(&[&[&["0.5"]]])
            .property("UpperText", Property::Text(upper))
            .property("LowerText", Property::Text(lower));
        read(&[frame], |frame| {
            let frame = frame.expect("a frame");
            let statement = frame.statement(0, &row(0.5, &[])).expect("a statement");
            (frame.notes, statement.modifiers, frame.unread)
        })
    };
    assert_eq!(
        beside(text(&["EACH LINE\r\\par ", "ELEMENT"]), text(&[""])),
        (vec!["EACH LINE\nELEMENT".to_owned()], vec![], false)
    );
    assert_eq!(
        beside(text(&[" "]), text(&["SEP REQT"])),
        (vec![], vec![ToleranceModifier::SeparateRequirement], false)
    );
    assert_eq!(
        beside(text(&["2X"]), text(&["K ", "<ARROW>", " L"])),
        (vec!["2X".to_owned()], vec![], true)
    );
}

#[test]
fn an_indication_beside_a_frame_is_unread() {
    let unread = |row: NamedEntity| {
        let records = [
            frame(&[&[&["0.5"]]]).list("IndicatorRows", &[row.entity_id]),
            row,
            NamedEntity::new(42, "AnnInlineIndication"),
        ];
        read(&records, |frame| frame.expect("a frame").unread)
    };
    let row = NamedEntity::new(41, "AnnIndicatorsRow");
    assert!(!unread(row.clone()));
    assert!(unread(row.clone().one("Indication", 42)));
    assert!(unread(row.list("Indicators", &[42])));
}

#[test]
fn only_one_control_frame_answers_a_link() {
    let entity = u32::from(FRAME);
    assert_eq!(linked(&link(entity)), Some(entity));
    for at in [0, 18, 29] {
        let mut other = link(entity);
        other[at] ^= 0x40;
        assert_eq!(linked(&other), None);
    }
    assert_eq!(linked(&link(entity)[..34]), None);
    let absent = NamedEntity::new(FRAME, "DrwText");
    assert!(read(&[absent], |frame| frame.is_none()));
    let extra = frame(&[&[&["0.5"]]]);
    let extra = NamedEntity {
        properties: vec![
            ("BoxNumber", Property::Integers(vec![1])),
            (
                "StringList",
                Property::Texts(vec![text(&["0.5"]), text(&["0.8"])]),
            ),
        ],
        ..extra
    };
    assert!(read(&[extra], |frame| frame.is_none()));
}
