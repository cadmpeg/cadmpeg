// SPDX-License-Identifier: Apache-2.0
//! Losses for dimensions whose value or kind is unread.

use super::*;
use crate::design_v11::parameters::{Decoded, Entries, Readings};
use cadmpeg_ir::design::parameter::DesignParameter;

/// Readings of a part whose lanes decode nothing.
fn nothing_decoded() -> Decoded<'static> {
    Decoded {
        parameters: std::collections::HashMap::default(),
        classes: std::collections::HashMap::default(),
        stated: std::collections::HashMap::default(),
        named: std::collections::HashMap::default(),
        numbered: std::collections::HashSet::new(),
        shown: std::collections::HashSet::new(),
    }
}

/// The histories of `native` whose first feature also states the empty values
/// `D0` to `D18`.
fn with_nineteen_values_added(
    native: &crate::native::SldprtNative,
) -> Vec<crate::records::FeatureHistory> {
    let mut enriched = native.feature_histories.clone();
    for i in 0..19 {
        enriched[0].features[0].parameters.insert(
            cadmpeg_core::text::NonBlankString::new(format!("D{i}")).unwrap(),
            String::new(),
        );
    }
    enriched
}

/// The parameters of `ir` and their losses, when the records of `native` are
/// entered as `enriched` and read with `readings`.
fn entry_parameters(
    ir: &CadIr,
    native: &crate::native::SldprtNative,
    enriched: &[crate::records::FeatureHistory],
    readings: &Readings<'_>,
) -> (Vec<DesignParameter>, Vec<LossNote>) {
    let timeline = crate::design_v11::tree::timeline(&native.feature_histories).unwrap();
    let (parameters, notes, _) = Entries::new(&native.feature_histories, enriched, &timeline)
        .unwrap()
        .parameters(&ir.design.scopes[0].definition, readings);
    (parameters, notes)
}

/// An unread-value loss among `notes` names `parameter` and states `reason`.
#[track_caller]
fn assert_named_unread(notes: &[LossNote], parameter: &DesignParameter, reason: &str) {
    assert!(notes.iter().any(|note| note.code
        == SldprtLossCode::DesignParameterValueUnread.kind()
        && note.message.contains(reason)
        && note.message.contains(parameter.id.as_str())));
}

#[test]
fn an_added_ambiguous_cell_uses_its_proven_class_value() {
    use crate::resolved_features::parameter_classes::{StatedParameter, Statement};
    let ir = part_with_history(
        br#"<Keywords><Feature Name="Pattern" Type="LPattern" id="7"/></Keywords>"#,
        &[],
    );
    let native = crate::test_support::native::sldprt_native(&ir);
    let mut enriched = native.feature_histories.clone();
    enriched[0].features[0]
        .parameters
        .insert(cadmpeg_core::nonblank_literal!("D2"), String::new());
    let mut read = crate::history::parameters::project_parameters(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &enriched,
    )
    .unwrap();
    read[0].native_ref = Some("scalar".into());
    let decoded = Decoded {
        parameters: read
            .iter()
            .map(|parameter| (parameter.id.as_str(), parameter))
            .collect(),
        classes: std::collections::HashMap::default(),
        stated: [("scalar", Statement::Parameter(StatedParameter::Length(0.0)))].into(),
        named: std::collections::HashMap::default(),
        numbered: std::collections::HashSet::new(),
        shown: std::collections::HashSet::new(),
    };
    let mut readings = Readings::new(decoded, None, None, std::collections::HashMap::default());
    let (parameters, notes) = entry_parameters(&ir, &native, &enriched, &readings);
    assert!(
        matches!(parameters[0].value, Some(cadmpeg_ir::design::parameter::ParameterValue::Number(value)) if value.get() == 0.0)
    );
    assert!(!notes
        .iter()
        .any(|note| note.code == SldprtLossCode::DesignParameterValueUnread.kind()));
    readings.decoded.stated.clear();
    let (parameters, notes) = entry_parameters(&ir, &native, &enriched, &readings);
    assert!(parameters[0].value.is_none());
    assert_named_unread(&notes, &parameters[0], "no readable source value");
}

#[test]
fn every_unread_added_parameter_is_named_in_a_loss() {
    let ir = part_with_history(
        br#"<Keywords><Feature Name="Pattern" Type="LPattern" id="7"/></Keywords>"#,
        &[],
    );
    let native = crate::test_support::native::sldprt_native(&ir);
    let enriched = with_nineteen_values_added(&native);
    let decoded = nothing_decoded();
    let readings = Readings::new(decoded, None, None, std::collections::HashMap::default());
    let (parameters, notes) = entry_parameters(&ir, &native, &enriched, &readings);
    assert_eq!(parameters.len(), 19);
    for parameter in &parameters {
        assert_named_unread(&notes, parameter, "");
    }
}

#[test]
fn every_raw_valued_untyped_parameter_is_named_in_a_loss() {
    let ir = part_with_history(
        br#"<Keywords><Feature Name="Pattern" Type="LPattern" id="7"/></Keywords>"#,
        &[],
    );
    let native = crate::test_support::native::sldprt_native(&ir);
    let enriched = with_nineteen_values_added(&native);
    let mut read = crate::history::parameters::project_parameters(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &enriched,
    )
    .unwrap();
    for parameter in &mut read {
        parameter.value = Some(crate::design_read::parameters::ParameterValue::Real(
            cadmpeg_ir::scalar::FiniteReal::new(0.25).unwrap(),
        ));
    }
    let decoded = Decoded::new(
        &read,
        &[],
        &crate::resolved_features::assembly::ConfigurationMaps::new(),
    );
    let readings = Readings::new(decoded, None, None, std::collections::HashMap::default());
    let (parameters, notes) = entry_parameters(&ir, &native, &enriched, &readings);
    assert_eq!(parameters.len(), 19);
    for parameter in &parameters {
        assert!(parameter.value.is_some());
        assert_named_unread(&notes, parameter, "dimension kind is unread");
    }
}

#[test]
fn every_untyped_dimension_is_named_in_a_loss() {
    use std::fmt::Write;
    let mut dimensions = String::new();
    for i in 0..19 {
        write!(dimensions, "<Dimension Name=\"D{i}\">3.9</Dimension>").unwrap();
    }
    let xml = format!("<Keywords><Feature Name=\"Odd\" Type=\"CustomOperation\" id=\"7\">{dimensions}</Feature></Keywords>");
    let ir = part_with_history(xml.as_bytes(), &[]);
    let native = crate::test_support::native::sldprt_native(&ir);
    let decoded = nothing_decoded();
    let readings = Readings::new(decoded, None, None, std::collections::HashMap::default());
    let (parameters, notes) = entry_parameters(&ir, &native, &native.feature_histories, &readings);
    assert_eq!(parameters.len(), 19);
    for parameter in &parameters {
        assert_named_unread(&notes, parameter, "");
    }
}

#[test]
fn a_bare_display_is_no_cache() {
    use cadmpeg_ir::design::units::{Quantity, ValueKind};

    let ir = part_with_history(
        br#"<Keywords Name="Bracket">
            <Extrusion Name="Boss" Type="BossExtrude" id="7">
                <Dimension Name="D1">25</Dimension>
            </Extrusion>
        </Keywords>"#,
        &[],
    );
    let native = crate::test_support::native::sldprt_native(&ir);
    let readings = parameter_readings(&native);
    let read = readings
        .iter()
        .find(|parameter| parameter.name == "D1")
        .unwrap();
    assert!(
        matches!(read.value, Some(crate::design_read::parameters::ParameterValue::Length(length)) if length.get() == 25.0)
    );
    let d1 = parameter_named(&ir, "D1");
    assert_eq!(d1.kind, Some(ValueKind::Quantity(Quantity::LENGTH)));
    assert_eq!(d1.value, None);
    assert_eq!(expression_json(d1)["kind"], "source");
    assert_eq!(expression_json(d1)["value"]["tokens"][0]["value"], "25");
    assert_no_design_findings(&ir);
}

/// A dimension without a value takes the reading of the one that it shows
/// again, through the records between them, where both have one text.
#[test]
fn a_dimension_takes_the_reading_of_the_one_that_it_shows_again() {
    use crate::design_v11::parameters::{Decoded, Entries, Readings};
    use cadmpeg_ir::design::expr::{Expression, ExpressionToken};
    use cadmpeg_ir::design::parameter::{ParameterDefinition, ParameterValue};
    use cadmpeg_ir::design::units::{Quantity, UnitSymbol, ValueKind};

    let ir = part_with_history(
        br#"<Keywords><Feature Name="Base" Type="Custom" id="7"><Dimension Name="D1">28</Dimension><Dimension Name="D2">5</Dimension><Dimension Name="D3">"D1" * 2</Dimension></Feature><Feature Name="Middle" Type="Custom" id="8"/><Feature Name="Last" Type="Custom" id="9"><Dimension Name="D1">28</Dimension><Dimension Name="D2">6</Dimension><Dimension Name="D3">"D1" * 2</Dimension></Feature></Keywords>"#,
        &[],
    );
    let native = crate::test_support::native::load_under(
        ir.native.namespace_any("sldprt").unwrap(),
        cadmpeg_core::decode::ResourceLimits::default(),
        ir.tolerances.linear,
    )
    .unwrap();
    let histories = &native.feature_histories;
    let decoded = Decoded {
        parameters: std::collections::HashMap::default(),
        classes: std::collections::HashMap::default(),
        stated: std::collections::HashMap::default(),
        named: std::collections::HashMap::default(),
        numbered: std::collections::HashSet::new(),
        shown: std::collections::HashSet::new(),
    };
    let unit = Some(UnitSymbol::Mm);
    let mut readings = Readings::new(decoded, unit, None, std::collections::HashMap::default());
    let timeline = crate::design_v11::tree::timeline(histories).unwrap();
    let mut entries = Entries::new(histories, histories, &timeline).unwrap();
    let record = |name: &str| {
        let mut records = histories[0].features.iter();
        records
            .find(|record| record.name == name)
            .unwrap()
            .id
            .as_str()
    };
    let owned = |entries: &Entries<'_>, record: &str, name: &str| {
        let feature = &timeline.features_by_record[record];
        entries.owned(feature, name).unwrap().clone()
    };
    for name in ["D1", "D2"] {
        let parameter = owned(&entries, record("Base"), name);
        let length = ValueKind::Quantity(Quantity::LENGTH);
        readings.bound.insert(parameter, length);
    }
    let value = |entries: &Entries<'_>, name: &str| {
        let id = owned(entries, record("Last"), name);
        let scope = &ir.design.scopes[0].definition;
        let (parameters, _, _) = entries.parameters(scope, &readings);
        let parameter = parameters.into_iter().find(|parameter| parameter.id == id);
        parameter.unwrap().value
    };
    assert_eq!(value(&entries, "D1"), None);
    entries.shown = [
        (record("Last"), vec![record("Middle")]),
        (record("Middle"), vec![record("Base")]),
    ]
    .into();
    assert!(
        matches!(value(&entries, "D1"), Some(ParameterValue::Number(value)) if value.get() == 28.0)
    );
    assert_eq!(value(&entries, "D2"), None);

    // An expression keeps the parameter of its own feature.
    let (parameters, _, _) = entries.parameters(&ir.design.scopes[0].definition, &readings);
    let [d1, d3] = ["D1", "D3"].map(|name| owned(&entries, record("Last"), name));
    let expression = parameters.iter().find(|parameter| parameter.id == d3);
    let ParameterDefinition::Expression(Expression::Source { tokens, .. }) =
        &expression.unwrap().definition
    else {
        panic!("a source expression")
    };
    let named = tokens.iter().filter_map(|token| match token {
        ExpressionToken::Reference(reference) => Some(format!("{reference:?}")),
        ExpressionToken::Text(_) => None,
    });
    let named = named.collect::<Vec<_>>();
    assert!(matches!(&named[..], [reference] if reference.contains(d1.as_str())));
}

/// Scalars of the class of plain reals state the kind of a dimension that is
/// bound to none of them, where each of them holds its value.
#[test]
fn plain_reals_of_one_value_type_an_unbound_dimension() {
    use crate::design_v11::parameters::NamedScalar;
    use crate::records::ArchiveParameterClass as Class;
    use crate::resolved_features::parameter_classes::{StatedParameter as Stated, Statement};

    let ir = part_with_history(
        br#"<Keywords><Feature Name="Bend" Type="SheetMetal" id="7"/></Keywords>"#,
        &[],
    );
    let native = crate::test_support::native::sldprt_native(&ir);
    let mut enriched = native.feature_histories.clone();
    enriched[0].features[0]
        .parameters
        .insert(cadmpeg_core::nonblank_literal!("D2"), String::new());
    let mut read = crate::history::parameters::project_parameters(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &enriched,
    )
    .unwrap();
    read[0].value = Some(crate::design_read::parameters::ParameterValue::Real(
        cadmpeg_ir::scalar::FiniteReal::new(0.5).unwrap(),
    ));
    let feature = enriched[0].features[0].id.clone();
    let scalar = |class, value| NamedScalar {
        stated: None,
        driving: false,
        value: Some(value),
        class: Some(class),
    };
    // The record of a scalar can state its class as well.
    let parameter = Statement::Parameter;
    let stating = |stated| NamedScalar {
        stated: Some(stated),
        ..scalar(Class::Scaler, 0.5)
    };
    for (scalars, plain) in [
        (
            vec![scalar(Class::Scaler, 0.5), scalar(Class::Scaler, 0.5)],
            true,
        ),
        (
            vec![scalar(Class::Scaler, 0.5), scalar(Class::Length, 0.5)],
            false,
        ),
        (
            vec![scalar(Class::Scaler, 0.5), scalar(Class::Scaler, 0.4)],
            false,
        ),
        (vec![stating(Statement::Contested)], false),
        (vec![stating(parameter(Stated::Length(0.5)))], false),
        (vec![stating(Statement::Assumed(Stated::Angle(0.5)))], false),
        (vec![stating(parameter(Stated::Scaler(0.5)))], true),
        (Vec::new(), false),
    ] {
        let mut decoded = nothing_decoded();
        decoded.parameters = read
            .iter()
            .map(|parameter| (parameter.id.as_str(), parameter))
            .collect();
        decoded.named = [((feature.as_str(), "D2"), scalars)].into();
        let readings = Readings::new(decoded, None, None, std::collections::HashMap::default());
        let (parameters, notes) = entry_parameters(&ir, &native, &enriched, &readings);
        assert!(parameters[0].value.is_some());
        let unread = notes
            .iter()
            .any(|note| note.code == SldprtLossCode::DesignParameterValueUnread.kind());
        assert_eq!(unread, !plain);
    }
}
