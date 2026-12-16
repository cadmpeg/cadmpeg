// SPDX-License-Identifier: Apache-2.0
//! Bare length displays whose value the scalars under the dimension's name
//! store: in the class their records state, or in no class the decoder reads.

use super::super::super::parameters::NamedScalar;
use super::*;
use crate::design_read::parameters::ParameterValue as Stored;
use crate::resolved_features::parameter_classes::{StatedParameter, Statement};
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterOwner, ParameterValue};
use cadmpeg_ir::design::units::{Quantity, UnitSymbol, ValueKind};
use cadmpeg_ir::scalar::Length;

/// One boss extrusion whose depth Keywords shows as `12.35`, in a part in
/// millimetres whose units table states two decimal places.
const KEYWORDS: &[u8] = br#"<Keywords Name="Bracket">
    <Extrusion Name="Boss" Type="BossExtrude" id="7">
        <Dimension Name="D1">12.35</Dimension>
    </Extrusion>
</Keywords>"#;

/// The depth the scalar stores, in metres, which `12.35` shows.
const DEPTH_M: f64 = 0.012_345_678;

const EPS_VALUE: f64 = 1.0e-9;

/// The depth parameter and the notes of the part whose decoder parameter
/// holds the display's number and whose extrusion holds the scalars `named`
/// under `D1`.
fn depth(named: &[NamedScalar]) -> (DesignParameter, Vec<cadmpeg_ir::report::loss::LossNote>) {
    let readings = [(
        "Boss",
        "D1",
        Stored::Length(Length::new(12.35).unwrap()),
        None,
    )];
    let named = named
        .iter()
        .map(|scalar| ("Boss", "D1", *scalar))
        .collect::<Vec<_>>();
    let (ir, parameters, notes) = parameters_with_scalars(
        KEYWORDS,
        &readings,
        &[],
        &[],
        &named,
        Some(UnitSymbol::Mm),
        Some(2),
    );
    let owner = ParameterOwner::Feature(feature_named(&ir, "Boss").id.clone());
    let parameter = parameters
        .into_iter()
        .find(|parameter| parameter.owner.as_ref() == Some(&owner))
        .expect("the depth parameter");
    (parameter, notes)
}

/// The millimetres of a length parameter's value.
fn millimetres(parameter: &DesignParameter) -> f64 {
    assert_eq!(
        parameter.kind,
        Some(ValueKind::Quantity(Quantity::LENGTH)),
        "{parameter:#?}"
    );
    let Some(ParameterValue::Number(value)) = parameter.value else {
        panic!("no value: {parameter:#?}");
    };
    value.get()
}

#[test]
fn a_length_kind_without_a_value_takes_the_length_its_named_scalar_states() {
    let (parameter, notes) = depth(&[NamedScalar {
        stated: Some(Statement::Parameter(StatedParameter::Length(DEPTH_M))),
        driving: false,
        value: Some(DEPTH_M),
    }]);
    assert!((millimetres(&parameter) - DEPTH_M * 1000.0).abs() <= EPS_VALUE);
    for code in [
        SldprtLossCode::DesignParameterDisplayRounded,
        SldprtLossCode::DesignParameterClassUnread,
    ] {
        assert!(note_of(&notes, code).is_none(), "{notes:#?}");
    }
}

#[test]
fn an_unclassed_scalar_that_shows_the_display_gives_the_length() {
    let unclassed = |metres| NamedScalar {
        stated: None,
        driving: false,
        value: Some(metres),
    };
    // A full turn under the same name shows no length near the display.
    let (parameter, notes) = depth(&[unclassed(std::f64::consts::TAU), unclassed(DEPTH_M)]);
    assert!((millimetres(&parameter) - DEPTH_M * 1000.0).abs() <= EPS_VALUE);
    assert!(
        note_of(&notes, SldprtLossCode::DesignParameterDisplayRounded).is_none(),
        "{notes:#?}"
    );
    let unread = note_of(&notes, SldprtLossCode::DesignParameterClassUnread)
        .expect("the length from an unclassed scalar is named");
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
fn unclassed_scalars_that_show_the_display_as_two_numbers_give_no_length() {
    let unclassed = |metres| NamedScalar {
        stated: None,
        driving: false,
        value: Some(metres),
    };
    // Both round to 12.35 mm at two places.
    let (parameter, notes) = depth(&[unclassed(DEPTH_M), unclassed(0.012_351)]);
    assert!((millimetres(&parameter) - 12.35).abs() <= EPS_VALUE);
    assert!(
        note_of(&notes, SldprtLossCode::DesignParameterDisplayRounded).is_some(),
        "{notes:#?}"
    );
    assert!(
        note_of(&notes, SldprtLossCode::DesignParameterClassUnread).is_none(),
        "{notes:#?}"
    );
}
