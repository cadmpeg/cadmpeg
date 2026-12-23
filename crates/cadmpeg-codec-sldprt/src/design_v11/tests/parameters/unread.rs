// SPDX-License-Identifier: Apache-2.0
//! Losses for dimensions whose value or kind is unread.

use super::*;

#[test]
fn an_added_ambiguous_cell_uses_its_proven_class_value() {
    use crate::design_v11::parameters::{Decoded, Entries, Readings};
    use crate::resolved_features::parameter_classes::{StatedParameter, Statement};
    let ir = part_with_history(
        br#"<Keywords><Feature Name="Pattern" Type="LPattern" id="7"/></Keywords>"#,
        &[],
    );
    let native = crate::test_support::native::load_under(
        ir.native.namespace_any("sldprt").unwrap(),
        cadmpeg_core::decode::ResourceLimits::default(),
        ir.tolerances.linear,
    )
    .unwrap();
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
    };
    let mut readings = Readings::new(decoded, None, None, std::collections::HashMap::default());
    let timeline = crate::design_v11::tree::timeline(&native.feature_histories).unwrap();
    let (parameters, notes, _) = Entries::new(&native.feature_histories, &enriched, &timeline)
        .unwrap()
        .parameters(&ir.design.scopes[0].definition, &readings);
    assert!(
        matches!(parameters[0].value, Some(cadmpeg_ir::design::parameter::ParameterValue::Number(value)) if value.get() == 0.0)
    );
    assert!(!notes
        .iter()
        .any(|note| note.code == SldprtLossCode::DesignParameterValueUnread.kind()));
    readings.decoded.stated.clear();
    let (parameters, notes, _) = Entries::new(&native.feature_histories, &enriched, &timeline)
        .unwrap()
        .parameters(&ir.design.scopes[0].definition, &readings);
    assert!(parameters[0].value.is_none());
    assert!(notes.iter().any(|note| note.code
        == SldprtLossCode::DesignParameterValueUnread.kind()
        && note.message.contains("no readable source value")
        && note.message.contains(parameters[0].id.as_str())));
}

#[test]
fn every_unread_added_parameter_is_named_in_a_loss() {
    use crate::design_v11::parameters::{Decoded, Entries, Readings};
    let ir = part_with_history(
        br#"<Keywords><Feature Name="Pattern" Type="LPattern" id="7"/></Keywords>"#,
        &[],
    );
    let native = crate::test_support::native::load_under(
        ir.native.namespace_any("sldprt").unwrap(),
        cadmpeg_core::decode::ResourceLimits::default(),
        ir.tolerances.linear,
    )
    .unwrap();
    let mut enriched = native.feature_histories.clone();
    for i in 0..19 {
        enriched[0].features[0].parameters.insert(
            cadmpeg_core::text::NonBlankString::new(format!("D{i}")).unwrap(),
            String::new(),
        );
    }
    let decoded = Decoded {
        parameters: std::collections::HashMap::default(),
        classes: std::collections::HashMap::default(),
        stated: std::collections::HashMap::default(),
        named: std::collections::HashMap::default(),
        numbered: std::collections::HashSet::new(),
    };
    let readings = Readings::new(decoded, None, None, std::collections::HashMap::default());
    let timeline = crate::design_v11::tree::timeline(&native.feature_histories).unwrap();
    let (parameters, notes, _) = Entries::new(&native.feature_histories, &enriched, &timeline)
        .unwrap()
        .parameters(&ir.design.scopes[0].definition, &readings);
    assert_eq!(parameters.len(), 19);
    for parameter in &parameters {
        assert!(notes.iter().any(|note| note.code
            == SldprtLossCode::DesignParameterValueUnread.kind()
            && note.message.contains(parameter.id.as_str())));
    }
}

#[test]
fn every_raw_valued_untyped_parameter_is_named_in_a_loss() {
    use crate::design_v11::parameters::{Decoded, Entries, Readings};
    let ir = part_with_history(
        br#"<Keywords><Feature Name="Pattern" Type="LPattern" id="7"/></Keywords>"#,
        &[],
    );
    let native = crate::test_support::native::load_under(
        ir.native.namespace_any("sldprt").unwrap(),
        cadmpeg_core::decode::ResourceLimits::default(),
        ir.tolerances.linear,
    )
    .unwrap();
    let mut enriched = native.feature_histories.clone();
    for i in 0..19 {
        enriched[0].features[0].parameters.insert(
            cadmpeg_core::text::NonBlankString::new(format!("D{i}")).unwrap(),
            String::new(),
        );
    }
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
    let timeline = crate::design_v11::tree::timeline(&native.feature_histories).unwrap();
    let (parameters, notes, _) = Entries::new(&native.feature_histories, &enriched, &timeline)
        .unwrap()
        .parameters(&ir.design.scopes[0].definition, &readings);
    assert_eq!(parameters.len(), 19);
    for parameter in &parameters {
        assert!(parameter.value.is_some());
        assert!(notes.iter().any(|note| note.code
            == SldprtLossCode::DesignParameterValueUnread.kind()
            && note.message.contains("dimension kind is unread")
            && note.message.contains(parameter.id.as_str())));
    }
}

#[test]
fn every_untyped_dimension_is_named_in_a_loss() {
    use crate::design_v11::parameters::{Decoded, Entries, Readings};
    use std::fmt::Write;
    let mut dimensions = String::new();
    for i in 0..19 {
        write!(dimensions, "<Dimension Name=\"D{i}\">3.9</Dimension>").unwrap();
    }
    let xml = format!("<Keywords><Feature Name=\"Odd\" Type=\"CustomOperation\" id=\"7\">{dimensions}</Feature></Keywords>");
    let ir = part_with_history(xml.as_bytes(), &[]);
    let native = crate::test_support::native::load_under(
        ir.native.namespace_any("sldprt").unwrap(),
        cadmpeg_core::decode::ResourceLimits::default(),
        ir.tolerances.linear,
    )
    .unwrap();
    let decoded = Decoded {
        parameters: std::collections::HashMap::default(),
        classes: std::collections::HashMap::default(),
        stated: std::collections::HashMap::default(),
        named: std::collections::HashMap::default(),
        numbered: std::collections::HashSet::new(),
    };
    let readings = Readings::new(decoded, None, None, std::collections::HashMap::default());
    let timeline = crate::design_v11::tree::timeline(&native.feature_histories).unwrap();
    let (parameters, notes, _) = Entries::new(
        &native.feature_histories,
        &native.feature_histories,
        &timeline,
    )
    .unwrap()
    .parameters(&ir.design.scopes[0].definition, &readings);
    assert_eq!(parameters.len(), 19);
    for parameter in &parameters {
        assert!(notes.iter().any(|note| note.code
            == SldprtLossCode::DesignParameterValueUnread.kind()
            && note.message.contains(parameter.id.as_str())));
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
