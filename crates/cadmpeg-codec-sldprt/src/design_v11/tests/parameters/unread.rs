// SPDX-License-Identifier: Apache-2.0
//! Losses for dimensions whose value or kind is unread.

use super::*;
use crate::design_v11::parameters::{Decoded, Entries, Readings};
use cadmpeg_ir::design::parameter::DesignParameter;

fn nothing_decoded() -> Decoded<'static> {
    Decoded {
        parameters: std::collections::HashMap::default(),
        classes: std::collections::HashMap::default(),
        stated: std::collections::HashMap::default(),
        named: std::collections::HashMap::default(),
        numbered: std::collections::HashSet::new(),
        shown: std::collections::HashSet::new(),
        loose: std::collections::HashSet::new(),
        by_name: std::collections::HashMap::new(),
        lanes: &[],
        votes: crate::resolved_features::stream_votes::StreamVotes::default(),
    }
}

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

#[track_caller]
fn assert_named_unread(notes: &[LossNote], parameter: &DesignParameter, reason: &str) {
    assert!(notes.iter().any(|note| note.code
        == SldprtLossCode::DesignParameterValueUnread.kind()
        && note.message.contains(reason)
        && note.message.contains(parameter.id.as_str())));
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
        loose: std::collections::HashSet::new(),
        by_name: std::collections::HashMap::new(),
        lanes: &[],
        votes: crate::resolved_features::stream_votes::StreamVotes::default(),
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
    entries.shown.records = [
        (record("Last"), vec![record("Middle")]),
        (record("Middle"), vec![record("Base")]),
    ]
    .into();
    assert!(
        matches!(value(&entries, "D1"), Some(ParameterValue::Number(value)) if value.get() == 28.0)
    );
    assert_eq!(value(&entries, "D2"), None);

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
        role: crate::records::FeatureInputScalarRole::Native,
        stream: None,
        value: Some(value),
        class: Some(class),
    };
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

/// A parameter of `Contents/Config-N` outside the feature objects names no feature, so only a sole
/// dimension of its name takes it, and only where its text shows the length.
#[test]
fn a_dimension_without_a_scalar_takes_the_loose_parameter_of_its_name() {
    let ir = part_with_history(
        br#"<Keywords><Feature Name="First" Type="Custom" id="7"><Dimension Name="D1">10</Dimension><Dimension Name="D2">10</Dimension><Dimension Name="D3">10</Dimension></Feature><Feature Name="Second" Type="Custom" id="8"><Dimension Name="D2">10</Dimension></Feature></Keywords>"#,
        &[],
    );
    let native = crate::test_support::native::sldprt_native(&ir);
    let histories = &native.feature_histories;
    let exact = crate::resolved_features::profiles::ExactProfiles {
        loose_parameters: [("D1", 0.01), ("D2", 0.01), ("D3", 0.02)]
            .map(|(name, length)| (name.to_owned(), length))
            .to_vec(),
        ..Default::default()
    };
    let mut decoded = nothing_decoded();
    decoded.hold_loose_parameters(histories, &exact);
    let readings = Readings::new(
        decoded,
        Some(cadmpeg_ir::design::units::UnitSymbol::Mm),
        None,
        std::collections::HashMap::default(),
    );
    let (parameters, notes) = entry_parameters(&ir, &native, histories, &readings);
    let valued = parameters
        .iter()
        .filter(|parameter| parameter.value.is_some());
    let [first] = valued.collect::<Vec<_>>()[..] else {
        panic!("one parameter has a value")
    };
    let assumed = notes
        .iter()
        .filter(|note| note.code == SldprtLossCode::DesignLooseParameterAssumed.kind());
    let [note] = assumed.collect::<Vec<_>>()[..] else {
        panic!("one loss names the parameter")
    };
    assert!(note.message.contains(first.id.as_str()));
}

#[test]
fn a_deep_constant_global_equation_is_named_unread() {
    let deep = format!("{}2*3", "-".repeat(65));
    let xml = format!(
        r#"<Keywords><Feature Type="EquationDriven"><Dimension Name="G1">{deep}</Dimension></Feature></Keywords>"#
    );
    let ir = part_with_history(xml.as_bytes(), &[]);
    let native = crate::test_support::native::sldprt_native(&ir);
    let histories = &native.feature_histories;
    let readings = Readings::new(
        nothing_decoded(),
        None,
        None,
        std::collections::HashMap::default(),
    );
    let timeline = crate::design_v11::tree::timeline(histories).unwrap();
    let entries = Entries::new(histories, histories, &timeline).unwrap();
    let (parameters, _, _) = entries.parameters(&ir.design.scopes[0].definition, &readings);
    let notes =
        entries.uncached_equations(&parameters, &readings, &std::collections::HashMap::new());
    let [global] = parameters.as_slice() else {
        panic!("one global parameter: {parameters:#?}");
    };
    assert!(global.value.is_none());
    assert_named_unread(&notes, global, "equation");
}
