// SPDX-License-Identifier: Apache-2.0
//! Dimensions for which the history shows no text.

use super::*;
use crate::design_v11::parameters::{Decoded, Entries, NamedScalar, Readings};
use crate::resolved_features::parameter_classes::{StatedParameter, Statement};
use cadmpeg_ir::design::units::{Quantity, UnitSymbol, ValueKind};

/// The kind and the presence of the value of a dimension without text whose feature stores
/// `scalars`.
fn read(scalars: &[Option<Statement>]) -> (Option<ValueKind>, bool) {
    let ir = part_with_history(
        br#"<Keywords><Feature Name="Boss1" id="7"><Dimension Name="D8"></Dimension></Feature></Keywords>"#,
        &[("moMacroFeature_c", "Boss1", 7)],
    );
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
    let unit = Some(UnitSymbol::Mm);
    let readings = Readings::new(decoded, unit, None, std::collections::HashMap::default());
    let timeline = crate::design_v11::tree::timeline(histories).unwrap();
    let entries = Entries::new(histories, histories, &timeline).unwrap();
    let (parameters, _, _) = entries.parameters(&ir.design.scopes[0].definition, &readings);
    let [parameter] = &parameters[..] else {
        panic!("one dimension")
    };
    (parameter.kind.clone(), parameter.value.is_some())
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
