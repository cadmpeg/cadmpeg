// SPDX-License-Identifier: Apache-2.0
//! Dimensions for which the history shows no text, or a label in place of the value.

use super::*;
use crate::design_v11::parameters::{Decoded, Entries, NamedScalar, Readings};
use crate::resolved_features::parameter_classes::{StatedParameter, Statement};
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterValue};
use cadmpeg_ir::design::units::{Quantity, UnitSymbol, ValueKind};

/// The kind and the presence of the value of a dimension without text whose feature stores
/// `scalars`.
fn read(scalars: &[Option<Statement>]) -> (Option<ValueKind>, bool) {
    read_with(scalars, |_, _| {})
}

fn read_with(
    scalars: &[Option<Statement>],
    change: impl for<'a> FnOnce(&mut Decoded<'a>, (&'a str, &'a str)),
) -> (Option<ValueKind>, bool) {
    let parameter = shown_as("", scalars, change);
    (parameter.kind, parameter.value.is_some())
}

/// The dimension that the history shows as `text`, and whose feature stores `scalars`.
fn shown_as(
    text: &str,
    scalars: &[Option<Statement>],
    change: impl for<'a> FnOnce(&mut Decoded<'a>, (&'a str, &'a str)),
) -> DesignParameter {
    let history = format!(
        r#"<Keywords><Feature Name="Boss1" id="7"><Dimension Name="D8">{text}</Dimension></Feature></Keywords>"#
    );
    let ir = part_with_history(history.as_bytes(), &[("moMacroFeature_c", "Boss1", 7)]);
    let native = crate::test_support::native::sldprt_native(&ir);
    let histories = &native.feature_histories;
    let maps = std::collections::HashMap::default();
    let mut decoded = Decoded::new(&[], &native.feature_input_lanes, &maps);
    let scalars = scalars.iter().map(|stated| NamedScalar {
        stated: *stated,
        driving: false,
        value: None,
        class: None,
    });
    let boss = histories[0].features[0].id.as_str();
    decoded.named.insert((boss, "D8"), scalars.collect());
    change(&mut decoded, (boss, "D8"));
    let unit = Some(UnitSymbol::Mm);
    let readings = Readings::new(decoded, unit, None, std::collections::HashMap::default());
    let timeline = crate::design_v11::tree::timeline(histories).unwrap();
    let entries = Entries::new(histories, histories, &timeline).unwrap();
    let (parameters, _, _) = entries.parameters(&ir.design.scopes[0].definition, &readings);
    let [parameter] = &parameters[..] else {
        panic!("one dimension")
    };
    parameter.clone()
}

#[test]
fn a_dimension_without_text_has_the_one_value_that_its_feature_stores() {
    let length = |metres| Some(Statement::Parameter(StatedParameter::Length(metres)));
    let angle = Some(Statement::Parameter(StatedParameter::Angle(0.0)));
    let known = |quantity| (Some(ValueKind::Quantity(quantity)), true);
    assert_eq!(read(&[length(0.0)]), known(Quantity::LENGTH));
    assert_eq!(read(&[angle]), known(Quantity::ANGLE));
    assert_eq!(
        read(&[length(0.002), length(0.002)]),
        known(Quantity::LENGTH)
    );
    for scalars in [
        &[][..],
        &[None],
        &[length(0.0), None],
        &[length(0.0), angle],
        &[length(0.0), length(0.002)],
        &[Some(Statement::Contested)],
    ] {
        assert!(!read(scalars).1);
    }
}

/// The lengths that the object shows, and those outside a feature object, belong to a dimension by
/// its text only.
#[test]
fn a_dimension_without_text_takes_no_length_that_a_text_would_show() {
    let length = [Some(Statement::Parameter(StatedParameter::Length(0.027)))];
    let shown = read_with(&length, |decoded, dimension| {
        decoded.shown.insert(dimension);
    });
    let loose = read_with(&length, |decoded, dimension| {
        decoded.loose.insert(dimension);
    });
    assert!(read(&length).1 && !shown.1 && !loose.1);
}

#[test]
fn a_label_gives_way_to_the_value_that_the_feature_stores() {
    const LABEL: &str = "1.5 GAP";
    let name = cadmpeg_ir::codec_name!("sldprt:dimension_text");
    let stored = [Some(Statement::Parameter(StatedParameter::Length(0.0015)))];
    let read = shown_as(LABEL, &stored, |_, _| {});
    assert_eq!(read.kind, Some(ValueKind::Quantity(Quantity::LENGTH)));
    let (read_kind, read_value) = (read.kind.clone(), read.value.clone());
    let Some(ParameterValue::Number(value)) = read.value else {
        panic!("a number")
    };
    assert!((value.get() - 1.5).abs() < 1.0e-12);
    assert_eq!(
        read.source_settings.get(&name),
        Some(&NativeOption::text(LABEL))
    );

    // The object of the dimension in its sketch stores the value too.
    let drawn = shown_as(LABEL, &[], |decoded, dimension| {
        let stored = vec![StatedParameter::Length(0.0015); 2];
        decoded.sketched.insert(dimension, stored);
    });
    assert_eq!((&drawn.kind, &drawn.value), (&read_kind, &read_value));
    let apart = shown_as(LABEL, &[], |decoded, dimension| {
        let stored = [0.0015, 0.002].map(StatedParameter::Length);
        decoded.sketched.insert(dimension, stored.to_vec());
    });
    assert_eq!(apart.kind, Some(ValueKind::Text));

    let unstored = shown_as(LABEL, &[], |_, _| {});
    assert_eq!(unstored.kind, Some(ValueKind::Text));
    assert!(unstored.source_settings.is_empty());
}
