// SPDX-License-Identifier: Apache-2.0
//! Bare length and angle displays whose value the scalars under the
//! dimension's name store: in the class their records state, or in no class
//! the decoder reads.

use super::super::super::parameters::NamedScalar;
use super::*;
use crate::design_read::parameters::ParameterValue as Stored;
use crate::records::ArchiveParameterClass;
use crate::resolved_features::parameter_classes::{StatedParameter, Statement};
use crate::test_support::design;
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterOwner, ParameterValue};
use cadmpeg_ir::design::units::{Quantity, UnitSymbol, ValueKind};
use cadmpeg_ir::scalar::{Angle, Length};

/// The depth the scalar stores, in metres, which `12.35` shows.
const DEPTH_M: f64 = 0.012_345_678;

const EPS_VALUE: f64 = 1.0e-9;

/// A feature of the part: its Keywords element, name and type.
struct Owner {
    element: &'static str,
    name: &'static str,
    kind: &'static str,
}

/// A boss extrusion, whose `D1` is a length.
const BOSS: Owner = Owner {
    element: "Extrusion",
    name: "Boss",
    kind: "BossExtrude",
};

/// A sketch, whose `D1` no feature dimension types.
const SKETCH: Owner = Owner {
    element: "Feature",
    name: "Sketch1",
    kind: "ProfileFeature",
};

/// The `D1` parameter and the notes of a part in millimetres, whose units
/// table states two decimal places, with one boss extrusion whose `D1`
/// Keywords shows as `display`, whose decoder parameter holds `reading`,
/// and whose extrusion holds the scalars `named` under `D1`.
fn dimension(
    display: &str,
    reading: Stored,
    named: &[NamedScalar],
) -> (DesignParameter, Vec<cadmpeg_ir::report::loss::LossNote>) {
    dimension_of(&BOSS, display, reading, named, (&[], &[]))
}

/// As [`dimension`], of the feature `owner`, where the decoder bound the
/// dimensions of `records` to a PMI record and the equation manager confirms
/// the metres it stores beside its others (see
/// [`parameters_with_scalars_and_records`]).
fn dimension_of(
    owner: &Owner,
    display: &str,
    reading: Stored,
    named: &[NamedScalar],
    records: Records<'_>,
) -> (DesignParameter, Vec<cadmpeg_ir::report::loss::LossNote>) {
    let Owner {
        element,
        name,
        kind,
    } = owner;
    let keywords = format!(
        r#"<Keywords Name="Bracket">
    <{element} Name="{name}" Type="{kind}" id="7">
        <Dimension Name="D1">{display}</Dimension>
    </{element}>
</Keywords>"#
    );
    let readings = [(*name, "D1", reading, None)];
    let named = named
        .iter()
        .map(|scalar| (*name, "D1", *scalar))
        .collect::<Vec<_>>();
    let (ir, parameters, notes) = parameters_with_scalars_and_records(
        keywords.as_bytes(),
        &readings,
        &[],
        &[],
        &named,
        records,
        (Some(UnitSymbol::Mm), Some(2)),
    );
    let owner = ParameterOwner::Feature(design::feature(&ir, name).id.clone());
    let parameter = parameters
        .into_iter()
        .find(|parameter| parameter.owner.as_ref() == Some(&owner))
        .expect("the D1 parameter");
    (parameter, notes)
}

/// The depth parameter of a part whose decoder parameter holds the
/// display's number `12.35`.
fn depth(named: &[NamedScalar]) -> (DesignParameter, Vec<cadmpeg_ir::report::loss::LossNote>) {
    dimension("12.35", Stored::Length(Length::new(12.35).unwrap()), named)
}

/// The angle parameter of a part whose decoder parameter holds the
/// display's number `degrees`, shown as `display`.
fn angle(
    display: &str,
    degrees: f64,
    named: &[NamedScalar],
) -> (DesignParameter, Vec<cadmpeg_ir::report::loss::LossNote>) {
    dimension(
        display,
        Stored::Angle(Angle::new(degrees.to_radians()).unwrap()),
        named,
    )
}

/// A scalar whose record states no parameter class, of archive class
/// `class`, storing `value`.
fn unclassed(value: f64, class: Option<ArchiveParameterClass>) -> NamedScalar {
    NamedScalar {
        stated: None,
        driving: false,
        value: Some(value),
        class,
    }
}

/// A scalar whose record states the length `metres`.
fn stated_length(metres: f64) -> NamedScalar {
    NamedScalar {
        stated: Some(Statement::Parameter(StatedParameter::Length(metres))),
        driving: false,
        value: Some(metres),
        class: None,
    }
}

/// The number of a parameter's value, of kind `quantity`.
fn number(parameter: &DesignParameter, quantity: Quantity) -> f64 {
    assert_eq!(
        parameter.kind,
        Some(ValueKind::Quantity(quantity)),
        "{parameter:#?}"
    );
    let Some(ParameterValue::Number(value)) = parameter.value else {
        panic!("no value: {parameter:#?}");
    };
    value.get()
}

/// Whether the notes name the display's rounded number and the class-unread
/// reading.
fn charged(notes: &[cadmpeg_ir::report::loss::LossNote]) -> (bool, bool) {
    (
        note_of(notes, SldprtLossCode::DesignParameterDisplayRounded).is_some(),
        note_of(notes, SldprtLossCode::DesignParameterClassUnread).is_some(),
    )
}

#[test]
fn a_length_kind_without_a_value_takes_the_length_its_named_scalar_states() {
    let (parameter, notes) = depth(&[stated_length(DEPTH_M)]);
    assert!((number(&parameter, Quantity::LENGTH) - DEPTH_M * 1000.0).abs() <= EPS_VALUE);
    assert_eq!(charged(&notes), (false, false), "{notes:#?}");
}

#[test]
fn an_unclassed_scalar_whose_real_shows_the_display_in_one_reading_gives_the_length() {
    // A full turn under the same name shows no length near the display.
    let (parameter, notes) = depth(&[
        unclassed(std::f64::consts::TAU, None),
        unclassed(DEPTH_M, None),
    ]);
    assert!((number(&parameter, Quantity::LENGTH) - DEPTH_M * 1000.0).abs() <= EPS_VALUE);
    assert_eq!(charged(&notes), (false, false), "{notes:#?}");
}

#[test]
fn an_unclassed_zero_whose_display_every_reading_shows_keeps_the_class_unread_note() {
    // The display `0` shows a zero real in metres, in degrees and as itself, so
    // the cell states no one class.
    let (parameter, notes) = dimension(
        "0",
        Stored::Length(Length::new(0.0).unwrap()),
        &[unclassed(0.0, None)],
    );
    assert_eq!(number(&parameter, Quantity::LENGTH), 0.0);
    assert_eq!(charged(&notes), (false, true), "{notes:#?}");
    let unread = note_of(&notes, SldprtLossCode::DesignParameterClassUnread).unwrap();
    assert!(
        unread.message.starts_with("1 parameters")
            && unread
                .message
                .ends_with(&format!(": {}", parameter.id.as_str())),
        "{}",
        unread.message
    );
}

#[test]
fn a_scalar_of_the_length_archive_class_gives_the_length_with_no_class_unread_note() {
    let (parameter, notes) = depth(&[unclassed(DEPTH_M, Some(ArchiveParameterClass::Length))]);
    assert!((number(&parameter, Quantity::LENGTH) - DEPTH_M * 1000.0).abs() <= EPS_VALUE);
    assert_eq!(charged(&notes), (false, false), "{notes:#?}");
}

#[test]
fn a_scalar_of_the_angle_archive_class_gives_no_length() {
    let (parameter, notes) = depth(&[unclassed(DEPTH_M, Some(ArchiveParameterClass::Angle))]);
    assert!((number(&parameter, Quantity::LENGTH) - 12.35).abs() <= EPS_VALUE);
    assert_eq!(charged(&notes), (true, false), "{notes:#?}");
}

#[test]
fn unclassed_scalars_that_show_the_display_as_two_numbers_give_no_length() {
    // Both round to 12.35 mm at two places.
    let (parameter, notes) = depth(&[unclassed(DEPTH_M, None), unclassed(0.012_351, None)]);
    assert!((number(&parameter, Quantity::LENGTH) - 12.35).abs() <= EPS_VALUE);
    assert_eq!(charged(&notes), (true, false), "{notes:#?}");
}

#[test]
fn an_unclassed_scalar_does_not_settle_stated_lengths_that_disagree() {
    // Both stated lengths show 12.35 mm and differ; the unclassed scalar
    // equals one of them.
    let (parameter, notes) = depth(&[
        stated_length(DEPTH_M),
        stated_length(0.012_351),
        unclassed(DEPTH_M, None),
    ]);
    assert!((number(&parameter, Quantity::LENGTH) - 12.35).abs() <= EPS_VALUE);
    assert_eq!(charged(&notes), (true, false), "{notes:#?}");
}

#[test]
fn an_unclassed_scalar_that_shows_an_angle_display_gives_its_radians() {
    let radians = 12.51_f64.to_radians();
    let (parameter, notes) = angle("12.5", 12.5, &[unclassed(radians, None)]);
    assert!((number(&parameter, Quantity::ANGLE) - radians).abs() <= EPS_VALUE);
    assert_eq!(charged(&notes), (false, false), "{notes:#?}");
}

#[test]
fn an_angle_display_without_decimals_takes_only_its_exact_number() {
    let (parameter, notes) = angle("45", 45.0, &[unclassed(44.7_f64.to_radians(), None)]);
    assert!((number(&parameter, Quantity::ANGLE) - std::f64::consts::FRAC_PI_4).abs() <= EPS_VALUE);
    assert_eq!(charged(&notes), (true, false), "{notes:#?}");
    let (parameter, notes) = angle("45", 45.0, &[unclassed(std::f64::consts::FRAC_PI_4, None)]);
    assert!((number(&parameter, Quantity::ANGLE) - std::f64::consts::FRAC_PI_4).abs() <= EPS_VALUE);
    assert_eq!(charged(&notes), (false, false), "{notes:#?}");
}

#[test]
fn a_pmi_bound_dimension_takes_no_unclassed_scalar() {
    // The PMI record's length differs from the display, and equals it.
    for (pmi, expected) in [(12.345, 12.345), (12.35, 12.35)] {
        let (parameter, notes) = dimension_of(
            &BOSS,
            "12.35",
            Stored::Length(Length::new(pmi).unwrap()),
            &[unclassed(DEPTH_M, None)],
            (&[("Boss", "D1")], &[]),
        );
        assert!(
            (number(&parameter, Quantity::LENGTH) - expected).abs() <= EPS_VALUE,
            "{pmi}: {parameter:#?}"
        );
        assert!(!charged(&notes).1, "{pmi}: {notes:#?}");
    }
}

#[test]
fn a_manager_confirmed_dimension_takes_no_unclassed_scalar() {
    // The manager stores 12.4 mm, which `12.35` does not show.
    let (parameter, notes) = dimension_of(
        &BOSS,
        "12.35",
        Stored::Length(Length::new(12.35).unwrap()),
        &[unclassed(DEPTH_M, None)],
        (&[], &[("Boss", "D1", 0.0124)]),
    );
    assert!(
        (number(&parameter, Quantity::LENGTH) - 12.35).abs() <= EPS_VALUE,
        "{parameter:#?}"
    );
    assert!(!charged(&notes).1, "{notes:#?}");
}

#[test]
fn a_dimension_whose_kind_no_source_gives_takes_no_unclassed_scalar() {
    let (parameter, notes) = dimension_of(
        &SKETCH,
        "12.35",
        Stored::Real(cadmpeg_ir::scalar::FiniteReal::new(12.35).unwrap()),
        &[unclassed(DEPTH_M, None)],
        (&[], &[]),
    );
    assert!(
        !matches!(
            parameter.kind,
            Some(ValueKind::Quantity(Quantity::LENGTH | Quantity::ANGLE))
        ),
        "{parameter:#?}"
    );
    assert!(
        !matches!(parameter.value, Some(ParameterValue::Number(value))
            if (value.get() - DEPTH_M * 1000.0).abs() <= EPS_VALUE),
        "{parameter:#?}"
    );
    assert!(!charged(&notes).1, "{notes:#?}");
}
