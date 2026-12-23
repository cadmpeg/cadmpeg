// SPDX-License-Identifier: Apache-2.0
//! Parameter decode tests of dimensions bound to PMI records and manager equations.

use super::*;

const EPS_EXACT: f64 = 1.0e-12;

/// The v11 parameters and notes of a part in millimetres, whose units table
/// states the length precision `places`, whose equation manager stores the metres of `manager` (feature, dimension, metres) beside
/// those dimensions, each confirmed by the line that drives it where
/// `confirmed`, whose decoder bound the dimensions `pmi` (feature,
/// dimension) to a PMI record, and the dimensions `contested` to a scalar
/// whose class token the class sources name differently.
fn parameters_with_manager(
    keywords: &[u8],
    manager: &[(&str, &str, f64)],
    confirmed: bool,
    pmi: &[(&str, &str)],
    contested: &[(&str, &str)],
    places: Option<u32>,
) -> (
    Vec<cadmpeg_ir::design::parameter::DesignParameter>,
    Vec<cadmpeg_ir::report::loss::LossNote>,
) {
    parameters_with_records(keywords, manager, &[], confirmed, pmi, contested, places)
}

/// [`parameters_with_manager`], where the object stream also states the
/// metres of `exact` (feature, dimension, metres) for dimensions.
pub(super) fn parameters_with_records(
    keywords: &[u8],
    manager: &[(&str, &str, f64)],
    exact: &[(&str, &str, f64)],
    confirmed: bool,
    pmi: &[(&str, &str)],
    contested: &[(&str, &str)],
    places: Option<u32>,
) -> (
    Vec<cadmpeg_ir::design::parameter::DesignParameter>,
    Vec<cadmpeg_ir::report::loss::LossNote>,
) {
    use crate::design_read::parameters::{Pmi, PmiDimensionSubtype};

    let ir = part_with_history(keywords, &[]);
    let native = crate::test_support::native::load_under(
        ir.native.namespace_any("sldprt").unwrap(),
        cadmpeg_core::decode::ResourceLimits::default(),
        ir.tolerances.linear,
    )
    .unwrap();
    let mut read = parameter_readings(&native);
    let positions = read
        .iter()
        .enumerate()
        .map(|(index, parameter)| ((parameter.owner.clone(), parameter.name.clone()), index))
        .collect::<std::collections::HashMap<_, _>>();
    let position =
        |feature: &str, name: &str| positions[&(Some(owner(&native, feature)), name.to_owned())];
    for (feature, name) in pmi {
        read[position(feature, name)].pmi = Some(Pmi {
            subtype: PmiDimensionSubtype::Linear,
            precision: 2,
            display_text: None,
            basic: false,
            inspection: false,
            reference_only: false,
            native_ref: "pmi-record".to_owned(),
        });
    }
    for (feature, name) in contested {
        let parameter = &mut read[position(feature, name)];
        parameter.value = None;
        parameter.native_ref = Some(format!("contested-{name}"));
    }
    let manager = manager
        .iter()
        .map(|(feature, name, metres)| (read[position(feature, name)].id.clone(), *metres))
        .collect::<std::collections::HashMap<_, _>>();
    let exact = exact
        .iter()
        .map(|(feature, name, metres)| (read[position(feature, name)].id.clone(), *metres))
        .collect::<std::collections::HashMap<_, _>>();
    let confirmed = if confirmed {
        manager.keys().cloned().collect()
    } else {
        std::collections::HashSet::new()
    };
    let mut decoded = crate::design_v11::parameters::Decoded::new(
        &read,
        &[],
        &crate::resolved_features::assembly::ConfigurationMaps::new(),
    );
    for (feature, name) in contested {
        decoded.stated.insert(
            read[position(feature, name)].native_ref.as_deref().unwrap(),
            crate::resolved_features::parameter_classes::Statement::Contested,
        );
    }
    let timeline = crate::design_v11::tree::timeline(&native.feature_histories).unwrap();
    let (parameters, notes, _) = crate::design_v11::parameters::Entries::new(
        &native.feature_histories,
        &native.feature_histories,
        &timeline,
    )
    .unwrap()
    .parameters(
        &ir.design.scopes[0].definition,
        &crate::design_v11::parameters::Readings {
            decoded,
            length_unit: Some(cadmpeg_ir::design::units::UnitSymbol::Mm),
            length_places: places,
            bound: std::collections::HashMap::new(),
            conic_ratio: std::collections::HashSet::new(),
            measured: std::collections::HashMap::new(),
            driven: std::collections::HashSet::new(),
            manager,
            confirmed,
            exact,
        },
    );
    (parameters, notes)
}

/// The kind and number of the parameter named `name` among `parameters`.
pub(super) fn kind_and_number(
    parameters: &[cadmpeg_ir::design::parameter::DesignParameter],
    name: &str,
) -> (Option<cadmpeg_ir::design::units::ValueKind>, Option<f64>) {
    let parameter = parameters
        .iter()
        .find(|parameter| {
            parameter
                .name
                .as_ref()
                .map(cadmpeg_core::text::NonBlankString::as_str)
                == Some(name)
        })
        .unwrap_or_else(|| panic!("{name}: {parameters:#?}"));
    let number = match &parameter.value {
        Some(cadmpeg_ir::design::parameter::ParameterValue::Number(value)) => Some(value.get()),
        _ => None,
    };
    (parameter.kind.clone(), number)
}

#[test]
fn a_pmi_bound_dimension_takes_no_length_the_manager_stores_beside_its_display() {
    use cadmpeg_ir::design::units::{Quantity, ValueKind};

    let keywords = br#"<Keywords Name="Bracket">
            <Feature Name="Sketch1" Type="ProfileFeature" id="7">
                <Dimension Name="D1">44</Dimension>
                <Dimension Name="D2">44</Dimension>
            </Feature>
        </Keywords>"#;
    let (parameters, _) = parameters_with_manager(
        keywords,
        &[("Sketch1", "D1", 0.044), ("Sketch1", "D2", 0.044)],
        false,
        &[("Sketch1", "D2")],
        &[],
        None,
    );
    let (kind, number) = kind_and_number(&parameters, "D1");
    assert_eq!(kind, Some(ValueKind::Quantity(Quantity::LENGTH)));
    assert!((number.unwrap() - 44.0).abs() < EPS_VALUE, "{number:?}");
    let (kind, number) = kind_and_number(&parameters, "D2");
    assert!(
        matches!(&kind, Some(ValueKind::Native(kind)) if kind.as_str() == "sldprt:dimension")
            && number.is_none(),
        "{kind:?} {number:?}"
    );
}

#[test]
fn a_pmi_bound_dimension_takes_no_length_its_line_gives() {
    use cadmpeg_ir::design::units::{Quantity, ValueKind};

    let keywords = br#"<Keywords Name="Bracket">
            <Feature Name="Sketch1" Type="ProfileFeature" id="7">
                <Dimension Name="D1">0.43</Dimension>
                <Dimension Name="D2">0.43</Dimension>
            </Feature>
        </Keywords>"#;
    let third = 0.0013 / 3.0;
    let (parameters, _) = parameters_with_manager(
        keywords,
        &[("Sketch1", "D1", third), ("Sketch1", "D2", third)],
        true,
        &[("Sketch1", "D2")],
        &[],
        Some(2),
    );
    let (kind, number) = kind_and_number(&parameters, "D1");
    assert_eq!(kind, Some(ValueKind::Quantity(Quantity::LENGTH)));
    assert!(
        (number.unwrap() - 1.3 / 3.0).abs() < EPS_EXACT,
        "{number:?}"
    );
    let (kind, number) = kind_and_number(&parameters, "D2");
    assert!(
        matches!(&kind, Some(ValueKind::Native(kind)) if kind.as_str() == "sldprt:dimension")
            && number.is_none(),
        "{kind:?} {number:?}"
    );
}

#[test]
fn a_line_confirms_a_rounded_length_only_at_the_stored_precision() {
    use cadmpeg_ir::design::units::{Quantity, ValueKind};

    // Every length display is a whole number, so a precision estimated from
    // the displays would allow half a millimetre. `8` shows the 7.823 mm that
    // D1's line gives at no decimal places; at two it shows 8.00.
    let keywords = br#"<Keywords Name="Bracket">
            <Feature Name="Sketch1" Type="ProfileFeature" id="7">
                <Dimension Name="D1">8</Dimension>
                <Dimension Name="D2">20</Dimension>
            </Feature>
        </Keywords>"#;
    let manager = [("Sketch1", "D1", 0.007_823), ("Sketch1", "D2", 0.02)];
    let (parameters, _) = parameters_with_manager(keywords, &manager, true, &[], &[], Some(0));
    let (kind, number) = kind_and_number(&parameters, "D1");
    assert_eq!(kind, Some(ValueKind::Quantity(Quantity::LENGTH)));
    assert!((number.unwrap() - 7.823).abs() < EPS_VALUE, "{number:?}");

    let (parameters, notes) = parameters_with_manager(keywords, &manager, true, &[], &[], Some(2));
    let (kind, number) = kind_and_number(&parameters, "D2");
    assert_eq!(kind, Some(ValueKind::Quantity(Quantity::LENGTH)));
    assert!((number.unwrap() - 20.0).abs() < EPS_VALUE, "{number:?}");
    let (kind, number) = kind_and_number(&parameters, "D1");
    assert!(
        matches!(&kind, Some(ValueKind::Native(kind)) if kind.as_str() == "sldprt:dimension")
            && number.is_none(),
        "{kind:?} {number:?}"
    );
    assert!(
        notes.iter().any(|note| note
            .message
            .contains("than the document's length precision")),
        "{notes:#?}"
    );
}

#[test]
fn a_kind_only_a_compound_lane_declaration_gives_is_named() {
    use crate::design_read::parameters::ParameterValue as Stored;
    use crate::design_v11::parameters::NamedScalar;
    use crate::resolved_features::parameter_classes::{StatedParameter, Statement};
    use cadmpeg_ir::design::units::{Quantity, UnitSymbol, ValueKind};

    // D1 and D2 are bound to scalars whose class a compound-file lane's own
    // declarations alone give and that the lane states, respectively. D3's
    // one scalar under its name is assumed; D4 has an assumed and a stated
    // scalar that agree.
    let keywords = br#"<Keywords Name="Bracket">
            <Feature Name="Sketch1" Type="ProfileFeature" id="7">
                <Dimension Name="D1">12</Dimension>
                <Dimension Name="D2">14</Dimension>
                <Dimension Name="D3">16</Dimension>
                <Dimension Name="D4">18</Dimension>
            </Feature>
        </Keywords>"#;
    let real = |value: f64| Stored::Real(value.try_into().unwrap());
    let readings = [
        ("Sketch1", "D1", real(0.012), Some("scalar-d1")),
        ("Sketch1", "D2", real(0.014), Some("scalar-d2")),
    ];
    let stated = [
        (
            "scalar-d1",
            Statement::Assumed(StatedParameter::Length(0.012)),
        ),
        (
            "scalar-d2",
            Statement::Parameter(StatedParameter::Length(0.014)),
        ),
    ];
    let scalar = |statement| NamedScalar {
        stated: Some(statement),
        driving: true,
        value: None,
        class: None,
    };
    let named = [
        (
            "Sketch1",
            "D3",
            scalar(Statement::Assumed(StatedParameter::Length(0.016))),
        ),
        (
            "Sketch1",
            "D4",
            scalar(Statement::Assumed(StatedParameter::Length(0.018))),
        ),
        (
            "Sketch1",
            "D4",
            scalar(Statement::Parameter(StatedParameter::Length(0.018))),
        ),
    ];
    let (_, parameters, notes) = parameters_with_scalars(
        keywords,
        &readings,
        &[],
        &stated,
        &named,
        Some(UnitSymbol::Mm),
        None,
    );
    let id = |name: &str| {
        let (kind, number) = kind_and_number(&parameters, name);
        assert_eq!(kind, Some(ValueKind::Quantity(Quantity::LENGTH)), "{name}");
        assert!(number.is_some(), "{name}");
        parameters
            .iter()
            .find(|parameter| {
                parameter
                    .name
                    .as_ref()
                    .map(cadmpeg_core::text::NonBlankString::as_str)
                    == Some(name)
            })
            .unwrap()
            .id
            .as_str()
            .to_owned()
    };
    let ids = ["D1", "D2", "D3", "D4"].map(id);
    for (name, number) in [("D1", 12.0), ("D2", 14.0), ("D3", 16.0), ("D4", 18.0)] {
        let (_, value) = kind_and_number(&parameters, name);
        assert!(
            (value.unwrap() - number).abs() < EPS_VALUE,
            "{name}: {value:?}"
        );
    }
    let assumed = note_of(&notes, SldprtLossCode::DesignParameterClassAssumed)
        .expect("the dimensions whose kind is assumed are named");
    assert!(
        assumed.message.starts_with("2 dimensions take their kind")
            && assumed
                .message
                .ends_with(&format!(": {}, {}", ids[0], ids[2])),
        "{}",
        assumed.message
    );
}

#[test]
fn the_manager_length_decides_a_dimension_whose_classes_disagree() {
    use cadmpeg_ir::design::units::{Quantity, ValueKind};

    // The class sources of the scalars bound to D1, D2 and D3 name different
    // classes. The equation manager stores D1's display as millimetres, and
    // D3's display rounds the length D3's line gives at the document's
    // precision; the length it stores beside D2 shows nothing D2 displays.
    let keywords = br#"<Keywords Name="Bracket">
            <Feature Name="Sketch1" Type="ProfileFeature" id="7">
                <Dimension Name="D1">44</Dimension>
                <Dimension Name="D2">12</Dimension>
                <Dimension Name="D3">0.43</Dimension>
            </Feature>
        </Keywords>"#;
    let dimensions = [("Sketch1", "D1"), ("Sketch1", "D2"), ("Sketch1", "D3")];
    let (parameters, notes) = parameters_with_manager(
        keywords,
        &[
            ("Sketch1", "D1", 0.044),
            ("Sketch1", "D2", 0.5),
            ("Sketch1", "D3", 0.0013 / 3.0),
        ],
        true,
        &[],
        &dimensions,
        Some(2),
    );
    let (kind, number) = kind_and_number(&parameters, "D1");
    assert_eq!(kind, Some(ValueKind::Quantity(Quantity::LENGTH)));
    assert!((number.unwrap() - 44.0).abs() < EPS_VALUE, "{number:?}");
    let (kind, number) = kind_and_number(&parameters, "D3");
    assert_eq!(kind, Some(ValueKind::Quantity(Quantity::LENGTH)));
    assert!(
        (number.unwrap() - 1.3 / 3.0).abs() < EPS_EXACT,
        "{number:?}"
    );
    let (kind, number) = kind_and_number(&parameters, "D2");
    assert!(
        matches!(&kind, Some(ValueKind::Native(kind)) if kind.as_str() == "sldprt:dimension")
            && number.is_none(),
        "{kind:?} {number:?}"
    );

    let id = |name: &str| {
        parameters
            .iter()
            .find(|parameter| {
                parameter
                    .name
                    .as_ref()
                    .map(cadmpeg_core::text::NonBlankString::as_str)
                    == Some(name)
            })
            .unwrap()
            .id
            .as_str()
            .to_owned()
    };
    let decided = note_of(&notes, SldprtLossCode::DesignParameterClassesDisagree)
        .expect("the dimensions the manager decided are named");
    assert!(
        decided
            .message
            .starts_with("2 dimensions whose scalars' parameter classes")
            && decided
                .message
                .ends_with(&format!(": {}, {}", id("D1"), id("D3"))),
        "{}",
        decided.message
    );
    let unvalued =
        note_of(&notes, SldprtLossCode::DesignParameterValueUnread).expect("D2 has no value");
    assert!(
        unvalued.message.ends_with(&format!(
            ": 1 whose scalars' parameter classes the decoder's class sources name differently \
             ({})",
            id("D2")
        )),
        "{}",
        unvalued.message
    );
}
