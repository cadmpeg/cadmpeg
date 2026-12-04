// SPDX-License-Identifier: Apache-2.0
//! Parameter decode tests of the v11 design of a part.

use super::*;

fn parameter_readings(
    native: &crate::native::SldprtNative,
) -> Vec<crate::design_read::parameters::Parameter> {
    crate::history::parameters::project_parameters(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &native.feature_histories,
    )
    .unwrap()
}

fn owner(native: &crate::native::SldprtNative, name: &str) -> cadmpeg_ir::design::ids::FeatureId {
    let record = native
        .feature_histories
        .iter()
        .flat_map(|history| &history.features)
        .find(|record| record.name == name)
        .unwrap();
    crate::history::project::neutral_feature_id(&record.id).unwrap()
}

fn parameter_named<'a>(
    ir: &'a CadIr,
    name: &str,
) -> &'a cadmpeg_ir::design::parameter::DesignParameter {
    ir.design
        .parameters
        .iter()
        .find(|parameter| {
            parameter
                .name
                .as_ref()
                .map(cadmpeg_core::text::NonBlankString::as_str)
                == Some(name)
        })
        .unwrap()
}

#[test]
fn an_added_ambiguous_cell_uses_its_proven_class_value() {
    use super::super::parameters::{Decoded, Entries, Readings};
    use crate::resolved_features::parameter_classes::{StatedParameter, Statement};
    let ir = part_with_history(
        br#"<Keywords><Feature Name="Pattern" Type="LPattern" id="7"/></Keywords>"#,
        &[],
    );
    let native = crate::test_support::native::load_under(
        ir.native.namespace("sldprt").unwrap(),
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
    };
    let mut readings = Readings::new(decoded, None, None, std::collections::HashMap::default());
    let timeline = super::super::tree::timeline(&native.feature_histories).unwrap();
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
    use super::super::parameters::{Decoded, Entries, Readings};
    let ir = part_with_history(
        br#"<Keywords><Feature Name="Pattern" Type="LPattern" id="7"/></Keywords>"#,
        &[],
    );
    let native = crate::test_support::native::load_under(
        ir.native.namespace("sldprt").unwrap(),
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
    };
    let readings = Readings::new(decoded, None, None, std::collections::HashMap::default());
    let timeline = super::super::tree::timeline(&native.feature_histories).unwrap();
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
    use super::super::parameters::{Decoded, Entries, Readings};
    let ir = part_with_history(
        br#"<Keywords><Feature Name="Pattern" Type="LPattern" id="7"/></Keywords>"#,
        &[],
    );
    let native = crate::test_support::native::load_under(
        ir.native.namespace("sldprt").unwrap(),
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
    let timeline = super::super::tree::timeline(&native.feature_histories).unwrap();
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
    use super::super::parameters::{Decoded, Entries, Readings};
    use std::fmt::Write;
    let mut dimensions = String::new();
    for i in 0..19 {
        write!(dimensions, "<Dimension Name=\"D{i}\">3.9</Dimension>").unwrap();
    }
    let xml = format!("<Keywords><Feature Name=\"Odd\" Type=\"CustomOperation\" id=\"7\">{dimensions}</Feature></Keywords>");
    let ir = part_with_history(xml.as_bytes(), &[]);
    let native = crate::test_support::native::load_under(
        ir.native.namespace("sldprt").unwrap(),
        cadmpeg_core::decode::ResourceLimits::default(),
        ir.tolerances.linear,
    )
    .unwrap();
    let decoded = Decoded {
        parameters: std::collections::HashMap::default(),
        classes: std::collections::HashMap::default(),
        stated: std::collections::HashMap::default(),
        named: std::collections::HashMap::default(),
    };
    let readings = Readings::new(decoded, None, None, std::collections::HashMap::default());
    let timeline = super::super::tree::timeline(&native.feature_histories).unwrap();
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
fn native_operation_keeps_properties_and_binds_dimensions() {
    use cadmpeg_ir::design::options::{BlankText, NativeOption};

    let source = with_history(
        sldprt_with_body(&triangle_body()),
        br#"<Keywords Name="Part">
            <Feature Name="Odd" Type="CustomOperation" id="11" Mode="custom" Empty=" ">
                <Dimension Name="D1">12.5mm</Dimension>
                <Dimension Name="D2">2</Dimension>
            </Feature>
        </Keywords>"#,
        &[],
    );
    let result = SldprtCodec
        .decode(
            &mut Cursor::new(native_envelope_fixture(&source)),
            &DecodeOptions::default(),
        )
        .unwrap();
    let ir = result.ir();
    let feature = feature_named(ir, "Odd");
    let FeatureOperation::Native { native_options, .. } = &feature.definition.operation else {
        panic!("native operation")
    };
    assert_eq!(
        native_options["sldprt:D1"],
        NativeOption::Length(Dimension::Parameter(parameter_named(ir, "D1").id.clone()))
    );
    assert!(
        matches!(&native_options["sldprt:Mode"], NativeOption::Text(Dimension::Literal(value)) if value.as_str() == "custom")
    );
    assert_eq!(
        native_options["sldprt:Empty"],
        NativeOption::Blank(BlankText::new(" ".to_owned()).unwrap())
    );
    assert!(!native_options.contains_key("sldprt:D2"));
    assert!(result.report().losses.iter().any(|loss| loss.code
        == SldprtLossCode::DesignNativeValueOmitted.kind()
        && loss.message.contains(feature.id.as_str())
        && loss.message.contains("D2")));
    assert_no_design_findings(ir);
}

#[test]
fn dimensions_and_global_variables_are_parameters_of_the_scope() {
    use cadmpeg_ir::design::parameter::{ParameterOwner, ParameterValue};
    use cadmpeg_ir::design::units::{Quantity, ValueKind};

    let ir = part_with_history(
        br#"<Keywords Name="Bracket">
            <Feature Name="Equations" Type="EquationDriven" id="16">
                <Dimension Name="wall">5</Dimension>
            </Feature>
            <Extrusion Name="Boss" Type="BossExtrude" id="7">
                <Dimension Name="D1">12.5mm</Dimension>
                <Dimension Name="D2" Value="10mm">"wall" * 2</Dimension>
                <Dimension Name="D3">0.5in</Dimension>
                <Dimension Name="D4">90deg</Dimension>
                <Dimension Name="D5">D1@Boss * 2</Dimension>
                <Dimension Name="D6">25</Dimension>
            </Extrusion>
        </Keywords>"#,
        &[],
    );
    let [scope] = ir.design.scopes.as_slice() else {
        panic!("one scope");
    };
    let boss = feature_named(&ir, "Boss").id.clone();
    assert!(ir
        .design
        .features
        .iter()
        .all(|feature| feature.name.as_deref() != Some("Equations")));
    for parameter in &ir.design.parameters {
        assert_eq!(parameter.scope, scope.definition);
    }

    let wall = parameter_named(&ir, "wall");
    assert_eq!(wall.owner, None);
    assert_eq!(wall.kind, Some(ValueKind::Quantity(Quantity::REAL)));
    assert_eq!(
        wall.value,
        Some(ParameterValue::Number(5.0.try_into().unwrap()))
    );
    assert_eq!(expression_json(wall)["value"]["text"], "5");

    let d1 = parameter_named(&ir, "D1");
    assert_eq!(d1.owner, Some(ParameterOwner::Feature(boss.clone())));
    let native = crate::test_support::native::sldprt_native(&ir);
    assert_eq!(
        d1.id,
        parameter_readings(&native)
            .iter()
            .find(|parameter| parameter.name == "D1")
            .unwrap()
            .id
    );
    assert_eq!(d1.kind, Some(ValueKind::Quantity(Quantity::LENGTH)));
    assert_eq!(
        d1.value,
        Some(ParameterValue::Number(12.5.try_into().unwrap()))
    );
    assert_eq!(expression_json(d1)["value"]["text"], "12.5[mm]");

    let d3 = parameter_named(&ir, "D3");
    assert_eq!(expression_json(d3)["value"]["text"], "0.5[in]");
    assert!(matches!(
        d3.value,
        Some(ParameterValue::Number(value)) if (value.get() - 12.7).abs() < 1.0e-9
    ));

    let d4 = parameter_named(&ir, "D4");
    assert_eq!(d4.kind, Some(ValueKind::Quantity(Quantity::ANGLE)));
    assert_eq!(expression_json(d4)["value"]["text"], "90[deg]");
    assert!(matches!(
        d4.value,
        Some(ParameterValue::Number(value))
            if (value.get() - std::f64::consts::FRAC_PI_2).abs() < 1.0e-12
    ));

    let d2 = parameter_named(&ir, "D2");
    assert_eq!(d2.kind, Some(ValueKind::Quantity(Quantity::LENGTH)));
    assert_eq!(
        d2.value,
        Some(ParameterValue::Number(10.0.try_into().unwrap()))
    );
    let source = expression_json(d2);
    assert_eq!(source["kind"], "source");
    assert_eq!(source["value"]["dialect"]["kind"], "solid_works");
    let tokens = &source["value"]["tokens"];
    assert_eq!(tokens[0]["kind"], "reference");
    assert_eq!(tokens[0]["value"]["target"]["value"], wall.id.as_str());
    assert_eq!(tokens[1]["value"], " * 2");

    let d5 = parameter_named(&ir, "D5");
    let tokens = &expression_json(d5)["value"]["tokens"];
    assert_eq!(tokens[0]["value"]["target"]["value"], d1.id.as_str());
    assert_eq!(d5.value, None);

    let d6 = parameter_named(&ir, "D6");
    assert!(
        matches!(&d6.kind, Some(ValueKind::Native(kind)) if kind.as_str() == "sldprt:dimension")
    );
    assert_eq!(d6.value, None);
    assert_eq!(expression_json(d6)["value"]["tokens"][0]["value"], "25");
    assert_no_design_findings(&ir);
}

/// A dimension takes its place in its feature's dimension list, also where
/// it reads a dimension listed after it.
#[test]
fn a_dimension_is_placed_by_its_feature_list() {
    let ir = part_with_history(
        br#"<Keywords Name="Bracket">
            <Extrusion Name="Boss" Type="BossExtrude" id="7">
                <Dimension Name="D2">D1@Boss * 2</Dimension>
                <Dimension Name="D1">12.5mm</Dimension>
            </Extrusion>
        </Keywords>"#,
        &[],
    );
    assert_eq!(parameter_named(&ir, "D2").position, Some(0));
    assert_eq!(parameter_named(&ir, "D1").position, Some(1));
    assert_no_design_findings(&ir);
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

/// The v11 parameters of a part whose decoder read each dimension named in
/// `readings` as the value and bound scalar given there, with the scalar
/// classes `classes`, and the notes of their reading.
fn parameters_with_readings(
    keywords: &[u8],
    readings: &[(
        &str,
        &str,
        crate::design_read::parameters::ParameterValue,
        Option<&str>,
    )],
    classes: &[(&str, crate::records::ArchiveParameterClass)],
    length_unit: Option<cadmpeg_ir::design::units::UnitSymbol>,
) -> (
    CadIr,
    Vec<cadmpeg_ir::design::parameter::DesignParameter>,
    Vec<cadmpeg_ir::report::loss::LossNote>,
) {
    parameters_with_scalars(keywords, readings, classes, &[], &[], length_unit, None)
}

/// The scalars a history feature holds under a dimension's name: feature
/// name, dimension name, and the scalar.
type NamedScalars<'a> = [(&'a str, &'a str, super::super::parameters::NamedScalar)];

/// As [`parameters_with_readings`], with what the records of the scalars
/// `stated` state of their parameters, the scalars `named` the features hold
/// under their dimensions' names, and the part's length precision
/// `length_places`.
fn parameters_with_scalars(
    keywords: &[u8],
    readings: &[(
        &str,
        &str,
        crate::design_read::parameters::ParameterValue,
        Option<&str>,
    )],
    classes: &[(&str, crate::records::ArchiveParameterClass)],
    stated: &[(&str, crate::resolved_features::parameter_classes::Statement)],
    named: &NamedScalars<'_>,
    length_unit: Option<cadmpeg_ir::design::units::UnitSymbol>,
    length_places: Option<u32>,
) -> (
    CadIr,
    Vec<cadmpeg_ir::design::parameter::DesignParameter>,
    Vec<cadmpeg_ir::report::loss::LossNote>,
) {
    let ir = part_with_history(keywords, &[]);
    let native = crate::test_support::native::load_under(
        ir.native.namespace("sldprt").unwrap(),
        cadmpeg_core::decode::ResourceLimits::default(),
        ir.tolerances.linear,
    )
    .unwrap();
    let mut read = parameter_readings(&native);
    for (feature, name, value, scalar) in readings {
        let owner = owner(&native, feature);
        let parameter = read
            .iter_mut()
            .find(|parameter| parameter.owner.as_ref() == Some(&owner) && parameter.name == *name)
            .unwrap();
        parameter.value = Some(value.clone());
        parameter.native_ref = scalar.map(str::to_owned);
    }
    let decoded = super::super::parameters::Decoded {
        parameters: read
            .iter()
            .map(|parameter| (parameter.id.as_str(), parameter))
            .collect(),
        classes: classes
            .iter()
            .map(|(scalar, class)| (*scalar, Some(*class)))
            .collect(),
        stated: stated.iter().copied().collect(),
        named: std::collections::HashMap::new(),
    };
    let mut decoded = decoded;
    for (feature, name, scalar) in named {
        let history = native
            .feature_histories
            .iter()
            .flat_map(|history| &history.features)
            .find(|candidate| candidate.name == *feature)
            .unwrap();
        decoded
            .named
            .entry((history.id.as_str(), *name))
            .or_default()
            .push(*scalar);
    }
    let timeline = super::super::tree::timeline(&native.feature_histories).unwrap();
    let (mut parameters, mut notes, bare) = super::super::parameters::Entries::new(
        &native.feature_histories,
        &native.feature_histories,
        &timeline,
    )
    .unwrap()
    .parameters(
        &ir.design.scopes[0].definition,
        &super::super::parameters::Readings {
            decoded,
            length_unit,
            length_places,
            bound: std::collections::HashMap::new(),
            measured: std::collections::HashMap::new(),
            driven: std::collections::HashSet::new(),
            manager: std::collections::HashMap::new(),
            confirmed: std::collections::HashSet::new(),
        },
    );
    notes.extend(super::super::equations::bare_references(
        &mut parameters,
        &bare,
        &timeline.features,
        length_unit,
        &ir.tolerances,
    ));
    (ir, parameters, notes)
}

/// The note of `code` among `notes`.
fn note_of(
    notes: &[cadmpeg_ir::report::loss::LossNote],
    code: crate::loss::SldprtLossCode,
) -> Option<&cadmpeg_ir::report::loss::LossNote> {
    notes.iter().find(|note| note.code == code.kind())
}

#[test]
fn a_dimension_caches_the_stored_value_not_its_display() {
    use crate::design_read::parameters::ParameterValue as Stored;
    use crate::records::ArchiveParameterClass;
    use cadmpeg_ir::design::parameter::{DimensionDisplay, ParameterValue};
    use cadmpeg_ir::design::units::{Quantity, ValueKind};
    use cadmpeg_ir::scalar::Length;

    let length = |millimetres: f64| Stored::Length(Length::new(millimetres).unwrap());
    let (ir, parameters, notes) = parameters_with_readings(
        br#"<Keywords Name="Bracket">
            <Extrusion Name="Inch" Type="BossExtrude" id="7">
                <Dimension Name="D1">1</Dimension>
            </Extrusion>
            <Extrusion Name="Centimetre" Type="BossExtrude" id="8">
                <Dimension Name="D1">1.5</Dimension>
            </Extrusion>
            <Extrusion Name="Rounded" Type="BossExtrude" id="9">
                <Dimension Name="D1">14.39</Dimension>
            </Extrusion>
            <Extrusion Name="Display" Type="BossExtrude" id="10">
                <Dimension Name="D1">12</Dimension>
            </Extrusion>
            <Fillet Name="Round" id="11">
                <Dimension Name="D1">R0.25</Dimension>
            </Fillet>
            <Feature Name="Pattern" Type="LPattern" id="12">
                <Dimension Name="D1">4</Dimension>
                <Dimension Name="D2">2.5</Dimension>
            </Feature>
        </Keywords>"#,
        &[
            ("Inch", "D1", length(25.4), None),
            ("Centimetre", "D1", length(15.0), None),
            ("Rounded", "D1", length(365.4552), Some("scalar-rounded")),
            ("Display", "D1", length(12.0), None),
            ("Round", "D1", length(6.35), None),
            ("Pattern", "D1", Stored::Integer(4), Some("scalar-count")),
            ("Pattern", "D2", Stored::Real(2.5.try_into().unwrap()), None),
        ],
        &[
            ("scalar-rounded", ArchiveParameterClass::Length),
            ("scalar-count", ArchiveParameterClass::Integer),
        ],
        None,
    );
    let named = |feature: &str, name: &str| {
        let owner = cadmpeg_ir::design::parameter::ParameterOwner::Feature(
            feature_named(&ir, feature).id.clone(),
        );
        parameters
            .iter()
            .find(|parameter| {
                parameter.owner.as_ref() == Some(&owner)
                    && parameter
                        .name
                        .as_ref()
                        .map(cadmpeg_core::text::NonBlankString::as_str)
                        == Some(name)
            })
            .unwrap_or_else(|| panic!("{feature} {name}: {parameters:#?}"))
    };
    for (feature, millimetres) in [
        ("Inch", Some(25.4)),
        ("Centimetre", Some(15.0)),
        ("Rounded", Some(365.4552)),
        ("Display", None),
        ("Round", Some(6.35)),
    ] {
        let parameter = named(feature, "D1");
        assert_eq!(
            parameter.kind,
            Some(ValueKind::Quantity(Quantity::LENGTH)),
            "{feature}"
        );
        let value = match parameter.value {
            Some(ParameterValue::Number(value)) => Some(value.get()),
            _ => None,
        };
        assert_eq!(value, millimetres, "{feature}");
        assert_eq!(expression_json(parameter)["kind"], "source", "{feature}");
    }
    assert_eq!(named("Round", "D1").display, Some(DimensionDisplay::Radius));
    let count = named("Pattern", "D1");
    assert_eq!(count.kind, Some(ValueKind::Integer));
    assert_eq!(count.value, Some(ParameterValue::Integer(4)));
    let unread = named("Pattern", "D2");
    assert!(
        matches!(&unread.kind, Some(ValueKind::Native(kind)) if kind.as_str() == "sldprt:dimension")
    );
    assert_eq!(unread.value, None);
    assert!(
        note_of(&notes, SldprtLossCode::DesignParameterDisplayRounded).is_none(),
        "{notes:?}"
    );
    let unvalued = note_of(&notes, SldprtLossCode::DesignParameterValueUnread)
        .expect("the dimensions with no value are named");
    assert_eq!(
        unvalued.message,
        format!(
            "Parameters whose dimension text is a bare number hold no value: 1 whose feature \
             holds no scalar under the dimension's name ({}); 1 lengths in a part whose length \
             unit is not read ({})",
            unread.id.as_str(),
            named("Display", "D1").id.as_str()
        )
    );
}

#[test]
fn an_unread_kind_keeps_the_number_its_bound_scalar_stores() {
    use crate::design_read::parameters::ParameterValue as Stored;
    use cadmpeg_ir::design::parameter::ParameterValue;
    use cadmpeg_ir::design::units::{UnitSymbol, ValueKind};

    let (_, parameters, notes) = parameters_with_readings(
        br#"<Keywords Name="Bracket">
            <Feature Name="Pattern" Type="LPattern" id="12">
                <Dimension Name="D2">12.7</Dimension>
                <Dimension Name="D4">3</Dimension>
                <Dimension Name="D5">7</Dimension>
            </Feature>
        </Keywords>"#,
        &[
            (
                "Pattern",
                "D2",
                Stored::Real(0.0127.try_into().unwrap()),
                Some("scalar-spacing"),
            ),
            ("Pattern", "D4", Stored::Integer(3), Some("scalar-count")),
            ("Pattern", "D5", Stored::Integer(7), None),
        ],
        &[],
        Some(UnitSymbol::Mm),
    );
    let named = |name: &str| {
        parameters
            .iter()
            .find(|parameter| {
                parameter
                    .name
                    .as_ref()
                    .map(cadmpeg_core::text::NonBlankString::as_str)
                    == Some(name)
            })
            .unwrap_or_else(|| panic!("{name}: {parameters:#?}"))
    };
    for (name, text, value) in [
        (
            "D2",
            "12.7",
            Some(ParameterValue::Number(0.0127.try_into().unwrap())),
        ),
        ("D4", "3", Some(ParameterValue::Integer(3))),
        ("D5", "7", None),
    ] {
        let parameter = named(name);
        assert!(
            matches!(&parameter.kind, Some(ValueKind::Native(kind)) if kind.as_str() == "sldprt:dimension"),
            "{name}"
        );
        assert_eq!(parameter.value, value, "{name}");
        let expression = expression_json(parameter);
        assert_eq!(expression["kind"], "source", "{name}");
        assert_eq!(expression["value"]["tokens"][0]["value"], text, "{name}");
    }
    let unvalued = notes
        .iter()
        .find(|note| {
            note.code == SldprtLossCode::DesignParameterValueUnread.kind()
                && note.message.contains("bare number hold no value")
        })
        .expect("the dimension with no value is named");
    assert!(
        unvalued.message.ends_with(&format!(
            ": 1 whose feature holds no scalar under the dimension's name ({})",
            named("D5").id.as_str()
        )),
        "{}",
        unvalued.message
    );
}

#[test]
fn a_length_display_is_a_literal_in_the_part_length_unit() {
    use crate::design_read::parameters::ParameterValue as Stored;
    use crate::records::ArchiveParameterClass;
    use cadmpeg_ir::design::parameter::{DimensionDisplay, ParameterValue};
    use cadmpeg_ir::design::units::{Quantity, UnitSymbol, ValueKind};
    use cadmpeg_ir::scalar::Length;

    let length = |millimetres: f64| Stored::Length(Length::new(millimetres).unwrap());
    let (ir, parameters, notes) = parameters_with_readings(
        br#"<Keywords Name="Bracket">
            <Extrusion Name="Stored" Type="BossExtrude" id="7">
                <Dimension Name="D1">1</Dimension>
            </Extrusion>
            <Extrusion Name="Rounded" Type="BossExtrude" id="9">
                <Dimension Name="D1">14.39</Dimension>
            </Extrusion>
            <Extrusion Name="Display" Type="BossExtrude" id="10">
                <Dimension Name="D1">12</Dimension>
            </Extrusion>
            <Fillet Name="Round" id="11">
                <Dimension Name="D1">R0.25</Dimension>
            </Fillet>
            <Feature Name="Pattern" Type="LPattern" id="12">
                <Dimension Name="D1">4</Dimension>
            </Feature>
        </Keywords>"#,
        &[
            ("Stored", "D1", length(25.4), None),
            ("Rounded", "D1", length(365.4552), Some("scalar-rounded")),
            ("Display", "D1", length(12.0), None),
            ("Round", "D1", length(6.35), None),
            ("Pattern", "D1", Stored::Integer(4), Some("scalar-count")),
        ],
        &[
            ("scalar-rounded", ArchiveParameterClass::Length),
            ("scalar-count", ArchiveParameterClass::Integer),
        ],
        Some(UnitSymbol::In),
    );
    let named = |feature: &str| {
        let owner = cadmpeg_ir::design::parameter::ParameterOwner::Feature(
            feature_named(&ir, feature).id.clone(),
        );
        parameters
            .iter()
            .find(|parameter| parameter.owner.as_ref() == Some(&owner))
            .unwrap_or_else(|| panic!("{feature}: {parameters:#?}"))
    };
    for (feature, literal, millimetres) in [
        ("Stored", "1[in]", 25.4),
        ("Rounded", "14.388[in]", 365.4552),
        ("Display", "12[in]", 12.0 * 25.4),
        ("Round", "0.25[in]", 6.35),
    ] {
        let parameter = named(feature);
        assert_eq!(
            parameter.kind,
            Some(ValueKind::Quantity(Quantity::LENGTH)),
            "{feature}"
        );
        let expression = expression_json(parameter);
        assert_eq!(expression["kind"], "neutral", "{feature}");
        assert_eq!(expression["value"]["text"], literal, "{feature}");
        let Some(ParameterValue::Number(value)) = parameter.value else {
            panic!("{feature} has no value");
        };
        assert!(
            (value.get() - millimetres).abs() <= 1e-9 * millimetres,
            "{feature}"
        );
    }
    assert_eq!(named("Round").display, Some(DimensionDisplay::Radius));
    assert_eq!(expression_json(named("Pattern"))["kind"], "source");
    let rounded = note_of(&notes, SldprtLossCode::DesignParameterDisplayRounded)
        .expect("the displayed literal is charged");
    assert_eq!(
        rounded.code,
        crate::loss::SldprtLossCode::DesignParameterDisplayRounded.kind()
    );
    assert!(
        rounded.message.starts_with("1 parameters")
            && rounded
                .message
                .ends_with(&format!(": {}", named("Display").id.as_str())),
        "{}",
        rounded.message
    );
}

#[test]
fn a_bare_display_takes_the_class_and_value_its_scalar_record_states() {
    use super::super::parameters::NamedScalar;
    use crate::design_read::parameters::ParameterValue as Stored;
    use crate::resolved_features::parameter_classes::{StatedParameter, Statement};
    use cadmpeg_ir::design::parameter::ParameterValue;
    use cadmpeg_ir::design::units::{Quantity, UnitSymbol, ValueKind};
    use cadmpeg_ir::scalar::Angle;

    let keywords = br#"<Keywords Name="Bracket">
            <Feature Name="Sketch1" Type="ProfileFeature" id="7">
                <Dimension Name="D1">17</Dimension>
                <Dimension Name="D2">25</Dimension>
                <Dimension Name="D3">6</Dimension>
                <Dimension Name="D4">30</Dimension>
                <Dimension Name="D5">12</Dimension>
                <Dimension Name="D6">30</Dimension>
                <Dimension Name="D7">8</Dimension>
                <Dimension Name="D8">240</Dimension>
                <Dimension Name="D9">5</Dimension>
            </Feature>
        </Keywords>"#;
    let driving = |stated| NamedScalar {
        stated: Some(Statement::Parameter(stated)),
        driving: true,
    };
    let shown = |stated| NamedScalar {
        stated: Some(Statement::Parameter(stated)),
        driving: false,
    };
    let named = [
        ("Sketch1", "D1", shown(StatedParameter::Length(0.009_156))),
        ("Sketch1", "D1", driving(StatedParameter::Length(0.017))),
        ("Sketch1", "D2", driving(StatedParameter::Length(0.026))),
        ("Sketch1", "D3", shown(StatedParameter::Count(6))),
        (
            "Sketch1",
            "D4",
            NamedScalar {
                stated: None,
                driving: true,
            },
        ),
        (
            "Sketch1",
            "D6",
            driving(StatedParameter::Angle(30f64.to_radians())),
        ),
        ("Sketch1", "D7", shown(StatedParameter::Length(0.008))),
        (
            "Sketch1",
            "D9",
            NamedScalar {
                stated: Some(Statement::Contested),
                driving: true,
            },
        ),
    ];
    let mistyped = [(
        "Sketch1",
        "D8",
        Stored::Angle(Angle::from_assigned_real(0.24.try_into().unwrap())),
        Some("scalar-d8"),
    )];
    let stated = [(
        "scalar-d8",
        Statement::Parameter(StatedParameter::Length(0.24)),
    )];
    let read =
        |unit| parameters_with_scalars(keywords, &mistyped, &[], &stated, &named, unit, None);
    let named_in = |parameters: &[cadmpeg_ir::design::parameter::DesignParameter], name: &str| {
        parameters
            .iter()
            .find(|parameter| {
                parameter
                    .name
                    .as_ref()
                    .map(cadmpeg_core::text::NonBlankString::as_str)
                    == Some(name)
            })
            .unwrap_or_else(|| panic!("{name}: {parameters:#?}"))
            .clone()
    };
    let number = |parameter: &cadmpeg_ir::design::parameter::DesignParameter| match parameter.value
    {
        Some(ParameterValue::Number(value)) => Some(value.get()),
        _ => None,
    };
    let unread = |parameter: &cadmpeg_ir::design::parameter::DesignParameter| {
        matches!(&parameter.kind, Some(ValueKind::Native(kind)) if kind.as_str() == "sldprt:dimension")
            && parameter.value.is_none()
    };

    let (_, parameters, notes) = read(Some(UnitSymbol::Mm));
    let d1 = named_in(&parameters, "D1");
    assert_eq!(d1.kind, Some(ValueKind::Quantity(Quantity::LENGTH)));
    assert!((number(&d1).unwrap() - 17.0).abs() <= 1e-9);
    assert_eq!(expression_json(&d1)["value"]["text"], "17[mm]");
    let d3 = named_in(&parameters, "D3");
    assert_eq!(d3.kind, Some(ValueKind::Integer));
    assert_eq!(d3.value, Some(ParameterValue::Integer(6)));
    let d6 = named_in(&parameters, "D6");
    assert_eq!(d6.kind, Some(ValueKind::Quantity(Quantity::ANGLE)));
    assert!((number(&d6).unwrap() - 30f64.to_radians()).abs() <= 1e-12);
    let d7 = named_in(&parameters, "D7");
    assert_eq!(d7.kind, Some(ValueKind::Quantity(Quantity::LENGTH)));
    assert!((number(&d7).unwrap() - 8.0).abs() <= 1e-9);
    let d8 = named_in(&parameters, "D8");
    assert_eq!(d8.kind, Some(ValueKind::Quantity(Quantity::LENGTH)));
    assert!((number(&d8).unwrap() - 240.0).abs() <= 1e-9);
    for name in ["D2", "D4", "D5", "D9"] {
        assert!(unread(&named_in(&parameters, name)), "{name}");
    }
    let note = note_of(
        &notes,
        crate::loss::SldprtLossCode::DesignParameterValueUnread,
    )
    .expect("the unread dimensions are named");
    for (name, why) in [
        (
            "D2",
            "whose stored values differ from the display or from each other",
        ),
        (
            "D4",
            "whose scalars' records state no parameter class the decoder reads",
        ),
        (
            "D5",
            "whose feature holds no scalar under the dimension's name",
        ),
        (
            "D9",
            "whose scalars' parameter classes the decoder's class sources name differently",
        ),
    ] {
        let id = named_in(&parameters, name).id;
        assert!(
            note.message.contains(&format!("1 {why} ({})", id.as_str())),
            "{name}: {}",
            note.message
        );
    }

    let (_, parameters, notes) = read(None);
    let d1 = named_in(&parameters, "D1");
    assert_eq!(d1.kind, Some(ValueKind::Quantity(Quantity::LENGTH)));
    assert!((number(&d1).unwrap() - 17.0).abs() <= 1e-9);
    assert_eq!(expression_json(&d1)["kind"], "source");
    let d2 = named_in(&parameters, "D2");
    assert!((number(&d2).unwrap() - 26.0).abs() <= 1e-9);
    assert!(unread(&named_in(&parameters, "D7")));
    let note = note_of(
        &notes,
        crate::loss::SldprtLossCode::DesignParameterValueUnread,
    )
    .unwrap();
    assert!(
        note.message.contains(&format!(
            "1 lengths in a part whose length unit is not read ({})",
            named_in(&parameters, "D7").id.as_str()
        )),
        "{}",
        note.message
    );
}

#[test]
fn a_contested_bound_scalar_gives_no_value() {
    use crate::design_read::parameters::ParameterValue as Stored;
    use crate::records::ArchiveParameterClass;
    use crate::resolved_features::parameter_classes::Statement;
    use cadmpeg_ir::design::units::{UnitSymbol, ValueKind};
    use cadmpeg_ir::scalar::{Angle, Length};

    // D1's earlier reading is an angle and D2's archive walk types its
    // scalar a length; the class token of each bound scalar is contested.
    let (_, parameters, notes) = parameters_with_scalars(
        br#"<Keywords Name="Bracket">
            <Feature Name="Sketch1" Type="ProfileFeature" id="7">
                <Dimension Name="D1">7</Dimension>
                <Dimension Name="D2">12</Dimension>
            </Feature>
        </Keywords>"#,
        &[
            (
                "Sketch1",
                "D1",
                Stored::Angle(Angle::from_assigned_real(0.007.try_into().unwrap())),
                Some("scalar-d1"),
            ),
            (
                "Sketch1",
                "D2",
                Stored::Length(Length::new(12.0).unwrap()),
                Some("scalar-d2"),
            ),
        ],
        &[("scalar-d2", ArchiveParameterClass::Length)],
        &[
            ("scalar-d1", Statement::Contested),
            ("scalar-d2", Statement::Contested),
        ],
        &[],
        Some(UnitSymbol::Mm),
        None,
    );
    let named = |name: &str| {
        parameters
            .iter()
            .find(|parameter| {
                parameter
                    .name
                    .as_ref()
                    .map(cadmpeg_core::text::NonBlankString::as_str)
                    == Some(name)
            })
            .unwrap_or_else(|| panic!("{name}: {parameters:#?}"))
    };
    for name in ["D1", "D2"] {
        let parameter = named(name);
        assert!(
            matches!(&parameter.kind, Some(ValueKind::Native(kind)) if kind.as_str() == "sldprt:dimension"),
            "{name}: {parameter:#?}"
        );
        assert_eq!(parameter.value, None, "{name}");
    }
    let unvalued = note_of(&notes, SldprtLossCode::DesignParameterValueUnread)
        .expect("the dimensions with no value are named");
    assert!(
        unvalued.message.ends_with(&format!(
            ": 2 whose scalars' parameter classes the decoder's class sources name differently \
             ({}, {})",
            named("D1").id.as_str(),
            named("D2").id.as_str()
        )),
        "{}",
        unvalued.message
    );
}

#[test]
fn an_archive_class_that_differs_from_the_stated_class_gives_no_value() {
    use crate::design_read::parameters::ParameterValue as Stored;
    use crate::records::ArchiveParameterClass;
    use crate::resolved_features::parameter_classes::{StatedParameter, Statement};
    use cadmpeg_ir::design::units::{Quantity, UnitSymbol, ValueKind};
    use cadmpeg_ir::scalar::Length;

    // The archive walk types both bound scalars as lengths. D1's record
    // states an angle; D2's states a length.
    let (_, parameters, notes) = parameters_with_scalars(
        br#"<Keywords Name="Bracket">
            <Feature Name="Sketch1" Type="ProfileFeature" id="7">
                <Dimension Name="D1">7</Dimension>
                <Dimension Name="D2">12</Dimension>
            </Feature>
        </Keywords>"#,
        &[
            (
                "Sketch1",
                "D1",
                Stored::Length(Length::new(7.0).unwrap()),
                Some("scalar-d1"),
            ),
            (
                "Sketch1",
                "D2",
                Stored::Length(Length::new(12.0).unwrap()),
                Some("scalar-d2"),
            ),
        ],
        &[
            ("scalar-d1", ArchiveParameterClass::Length),
            ("scalar-d2", ArchiveParameterClass::Length),
        ],
        &[
            (
                "scalar-d1",
                Statement::Parameter(StatedParameter::Angle(7f64.to_radians())),
            ),
            (
                "scalar-d2",
                Statement::Parameter(StatedParameter::Length(0.012)),
            ),
        ],
        &[],
        Some(UnitSymbol::Mm),
        None,
    );
    let named = |name: &str| {
        parameters
            .iter()
            .find(|parameter| {
                parameter
                    .name
                    .as_ref()
                    .map(cadmpeg_core::text::NonBlankString::as_str)
                    == Some(name)
            })
            .unwrap_or_else(|| panic!("{name}: {parameters:#?}"))
    };
    let d1 = named("D1");
    assert!(
        matches!(&d1.kind, Some(ValueKind::Native(kind)) if kind.as_str() == "sldprt:dimension"),
        "{d1:#?}"
    );
    assert_eq!(d1.value, None);
    assert_eq!(
        named("D2").kind,
        Some(ValueKind::Quantity(Quantity::LENGTH))
    );
    assert!(named("D2").value.is_some());
    let unvalued = note_of(&notes, SldprtLossCode::DesignParameterValueUnread)
        .expect("the dimension with no value is named");
    assert!(
        unvalued.message.ends_with(&format!(
            ": 1 whose scalars' parameter classes the decoder's class sources name differently \
             ({})",
            d1.id.as_str()
        )),
        "{}",
        unvalued.message
    );
}

#[test]
fn a_bare_length_display_shows_its_scalar_at_the_part_length_precision() {
    use super::super::parameters::NamedScalar;
    use crate::resolved_features::parameter_classes::{StatedParameter, Statement};
    use cadmpeg_ir::design::parameter::ParameterValue;
    use cadmpeg_ir::design::units::{Quantity, UnitSymbol, ValueKind};

    let keywords = br#"<Keywords Name="Bracket">
            <Feature Name="Sketch1" Type="ProfileFeature" id="7">
                <Dimension Name="D1">6</Dimension>
                <Dimension Name="D2">6.42</Dimension>
                <Dimension Name="D3">8</Dimension>
                <Dimension Name="D4">30</Dimension>
            </Feature>
        </Keywords>"#;
    let shown = |stated| NamedScalar {
        stated: Some(Statement::Parameter(stated)),
        driving: false,
    };
    let named = [
        ("Sketch1", "D1", shown(StatedParameter::Length(0.006_418_3))),
        ("Sketch1", "D2", shown(StatedParameter::Length(0.006_418_3))),
        ("Sketch1", "D3", shown(StatedParameter::Length(0.008))),
        (
            "Sketch1",
            "D4",
            shown(StatedParameter::Angle(30.4f64.to_radians())),
        ),
    ];
    let read = |places| {
        parameters_with_scalars(
            keywords,
            &[],
            &[],
            &[],
            &named,
            Some(UnitSymbol::Mm),
            places,
        )
    };
    let value = |parameters: &[cadmpeg_ir::design::parameter::DesignParameter], name: &str| {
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
        match (&parameter.kind, &parameter.value) {
            (Some(ValueKind::Quantity(quantity)), Some(ParameterValue::Number(value))) => {
                Some((*quantity, value.get()))
            }
            (Some(ValueKind::Native(kind)), None) if kind.as_str() == "sldprt:dimension" => None,
            other => panic!("{name}: {other:?}"),
        }
    };
    let length = |millimetres: f64| Some((Quantity::LENGTH, millimetres));
    let close = |got: Option<(Quantity, f64)>, want: Option<(Quantity, f64)>| match (got, want) {
        (Some((got_kind, got)), Some((want_kind, want))) => {
            got_kind == want_kind && (got - want).abs() <= 1e-9
        }
        (got, want) => got.is_none() && want.is_none(),
    };
    let angle = Some((Quantity::ANGLE, 30.4f64.to_radians()));

    // Two places: `6` is 6.00, which 6.4183 mm does not show; `6.42` is.
    let (_, parameters, notes) = read(Some(2));
    for (name, want) in [
        ("D1", None),
        ("D2", length(6.418_3)),
        ("D3", length(8.0)),
        ("D4", angle),
    ] {
        assert!(
            close(value(&parameters, name), want),
            "{name}: {parameters:#?}"
        );
    }
    let note = note_of(
        &notes,
        crate::loss::SldprtLossCode::DesignParameterValueUnread,
    )
    .expect("D1 is named");
    assert!(
        note.message
            .contains("1 whose stored values differ from the display or from each other"),
        "{}",
        note.message
    );

    // Four places: `6.42` is 6.4200, which 6.4183 mm does not show.
    let (_, parameters, _) = read(Some(4));
    assert!(close(value(&parameters, "D2"), None));
    assert!(close(value(&parameters, "D3"), length(8.0)));

    // No places, or none stated: the display's own last place.
    for places in [Some(0), None] {
        let (_, parameters, _) = read(places);
        assert!(
            close(value(&parameters, "D1"), length(6.418_3)),
            "{places:?}"
        );
        assert!(
            close(value(&parameters, "D2"), length(6.418_3)),
            "{places:?}"
        );
    }
}

#[test]
fn a_bound_scalar_shows_a_bare_length_display_at_the_part_length_precision() {
    use crate::design_read::parameters::ParameterValue as Stored;
    use crate::resolved_features::parameter_classes::{StatedParameter, Statement};
    use cadmpeg_ir::design::parameter::ParameterValue;
    use cadmpeg_ir::design::units::{Quantity, UnitSymbol, ValueKind};

    let keywords = br#"<Keywords Name="Bracket">
            <Feature Name="Sketch1" Type="ProfileFeature" id="7">
                <Dimension Name="D1">6</Dimension>
                <Dimension Name="D2">6.42</Dimension>
            </Feature>
        </Keywords>"#;
    // The decoder's values carry no length, so only the bound scalars'
    // records can make the dimensions lengths.
    let real = || Stored::Real(0.006_418_3.try_into().unwrap());
    let bound = [
        ("Sketch1", "D1", real(), Some("scalar-d1")),
        ("Sketch1", "D2", real(), Some("scalar-d2")),
    ];
    let stated = [
        (
            "scalar-d1",
            Statement::Parameter(StatedParameter::Length(0.006_418_3)),
        ),
        (
            "scalar-d2",
            Statement::Parameter(StatedParameter::Length(0.006_418_3)),
        ),
    ];
    let read = |places| {
        parameters_with_scalars(
            keywords,
            &bound,
            &[],
            &stated,
            &[],
            Some(UnitSymbol::Mm),
            places,
        )
        .1
    };
    let reading = |parameters: &[cadmpeg_ir::design::parameter::DesignParameter], name: &str| {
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
        match (&parameter.kind, &parameter.value) {
            (Some(ValueKind::Quantity(Quantity::LENGTH)), Some(ParameterValue::Number(value))) => {
                assert!((value.get() - 6.418_3).abs() <= 1e-9, "{name}: {value:?}");
                true
            }
            (Some(ValueKind::Native(kind)), _) if kind.as_str() == "sldprt:dimension" => false,
            other => panic!("{name}: {other:?}"),
        }
    };

    // Two places: `6` is 6.00, which 6.4183 mm does not show; `6.42` is.
    let parameters = read(Some(2));
    assert!(!reading(&parameters, "D1"), "{parameters:#?}");
    assert!(reading(&parameters, "D2"), "{parameters:#?}");

    // None stated: the display's own last place, which 6.4183 mm shows.
    let parameters = read(None);
    assert!(reading(&parameters, "D1"), "{parameters:#?}");
    assert!(reading(&parameters, "D2"), "{parameters:#?}");
}

/// The neutral expression `text` over `targets`, as a parameter definition.
fn neutral_definition(
    text: &str,
    targets: &[&cadmpeg_ir::design::ids::ParameterId],
) -> cadmpeg_ir::design::parameter::ParameterDefinition {
    use cadmpeg_ir::design::dimension::{ParameterRef, RefTarget};
    use cadmpeg_ir::design::expr::{parse, Expression, Neutral};

    let references = targets
        .iter()
        .map(|target| ParameterRef {
            target: RefTarget::Parameter((*target).clone()),
            through: None,
        })
        .collect::<Vec<_>>();
    cadmpeg_ir::design::parameter::ParameterDefinition::Expression(Expression::Neutral(Neutral(
        parse(text, &references, &[]).unwrap(),
    )))
}

#[test]
fn a_bare_reference_of_the_same_kind_is_a_neutral_link() {
    let ir = part_with_history(
        br#"<Keywords Name="Bracket">
            <Feature Name="Equations" Type="EquationDriven" id="16">
                <Dimension Name="wall">5</Dimension>
                <Dimension Name="rib">"wall"</Dimension>
            </Feature>
            <Extrusion Name="Boss" Type="BossExtrude" id="7">
                <Dimension Name="D1">12.5mm</Dimension>
                <Dimension Name="D2" Value="12.5mm">"D1@Boss"</Dimension>
                <Dimension Name="D3" Value="12.5mm"> D1 </Dimension>
            </Extrusion>
        </Keywords>"#,
        &[],
    );
    let d1 = parameter_named(&ir, "D1").id.clone();
    for name in ["D2", "D3"] {
        let parameter = parameter_named(&ir, name);
        assert_eq!(
            parameter.definition,
            neutral_definition("$0", &[&d1]),
            "{name}"
        );
    }
    let wall = parameter_named(&ir, "wall").id.clone();
    assert_eq!(
        parameter_named(&ir, "rib").definition,
        neutral_definition("$0", &[&wall])
    );
    assert_no_design_findings(&ir);
}

#[test]
fn a_reference_to_a_parameter_of_another_kind_states_its_tested_unit_blind_tree_or_text() {
    use crate::design_read::parameters::ParameterValue as Stored;
    use cadmpeg_ir::design::expr::{Expression, ExpressionDialect, ExpressionToken};
    use cadmpeg_ir::design::parameter::ParameterDefinition;
    use cadmpeg_ir::design::units::{Quantity, UnitSymbol, ValueKind};
    use cadmpeg_ir::scalar::{Angle, Length};

    let (_, parameters, losses) = parameters_with_readings(
        br#"<Keywords Name="Bracket">
            <Feature Name="Equations" Type="EquationDriven" id="16">
                <Dimension Name="wall">5</Dimension>
                <Dimension Name="count">"D6@Pattern"</Dimension>
            </Feature>
            <Extrusion Name="Boss" Type="BossExtrude" id="7">
                <Dimension Name="D1" Value="5mm">"wall"</Dimension>
                <Dimension Name="D2" Value="10deg">"wall"</Dimension>
                <Dimension Name="D3">"D1@Boss"</Dimension>
                <Dimension Name="D4"> "D1@Boss" </Dimension>
                <Dimension Name="D5">"wall"</Dimension>
            </Extrusion>
            <Feature Name="Pattern" Type="LPattern" id="12">
                <Dimension Name="D6">4</Dimension>
                <Dimension Name="D7">2.5</Dimension>
                <Dimension Name="D8">"D7@Pattern"</Dimension>
            </Feature>
        </Keywords>"#,
        &[
            (
                "Boss",
                "D1",
                Stored::Length(Length::new(5.0).unwrap()),
                None,
            ),
            ("Boss", "D2", Stored::Angle(Angle::new(0.1).unwrap()), None),
            ("Boss", "D3", Stored::Angle(Angle::new(0.1).unwrap()), None),
            ("Boss", "D4", Stored::Angle(Angle::new(0.1).unwrap()), None),
            (
                "Boss",
                "D5",
                Stored::Length(Length::new(5.0).unwrap()),
                None,
            ),
            ("Pattern", "D6", Stored::Integer(4), Some("scalar-count")),
        ],
        &[(
            "scalar-count",
            crate::records::ArchiveParameterClass::Integer,
        )],
        Some(UnitSymbol::Mm),
    );
    let named = |name: &str| {
        parameters
            .iter()
            .find(|parameter| {
                parameter
                    .name
                    .as_ref()
                    .map(cadmpeg_core::text::NonBlankString::as_str)
                    == Some(name)
            })
            .unwrap_or_else(|| panic!("{name}: {parameters:#?}"))
    };
    let text = |text: &str| {
        ParameterDefinition::Expression(Expression::Source {
            dialect: ExpressionDialect::SolidWorks,
            tokens: vec![ExpressionToken::Text(text.to_owned())],
            unplaced: Vec::new(),
        })
    };
    let wall = named("wall").id.clone();
    assert_eq!(
        named("D1").kind,
        Some(ValueKind::Quantity(Quantity::LENGTH))
    );
    assert_eq!(
        named("D1").definition,
        neutral_definition("$0 * 1[mm]", &[&wall])
    );
    for (name, whole) in [
        ("D2", "\"wall\""),
        ("D3", "\"D1@Boss\""),
        ("D4", "\"D1@Boss\""),
    ] {
        assert_eq!(
            named(name).kind,
            Some(ValueKind::Quantity(Quantity::ANGLE)),
            "{name}"
        );
        assert_eq!(named(name).definition, text(whole), "{name}");
    }
    assert_eq!(
        named("D5").kind,
        Some(ValueKind::Quantity(Quantity::LENGTH))
    );
    assert_eq!(named("D5").definition, text("\"wall\""));
    // A global set to a count is one reference, stated with no value to test
    // it against, as an equation-manager line that is one reference is.
    assert_eq!(
        named("count").kind,
        Some(ValueKind::Quantity(Quantity::REAL))
    );
    assert_eq!(named("D6").kind, Some(ValueKind::Integer));
    assert_eq!(
        named("count").definition,
        neutral_definition("$0", &[&named("D6").id])
    );
    // Two dimensions of the one unread kind, one set to the other.
    assert!(
        matches!(&named("D7").kind, Some(ValueKind::Native(_))),
        "{:?}",
        named("D7").kind
    );
    assert_eq!(named("D8").kind, named("D7").kind);
    assert_eq!(named("D8").definition, text("\"D7@Pattern\""));
    // D7's bare number holds no value, which its own note names.
    let as_text = losses
        .iter()
        .filter(|loss| {
            loss.code == crate::loss::SldprtLossCode::DesignParameterReferenceAsText.kind()
        })
        .collect::<Vec<_>>();
    let [disagrees, untyped, untested] = as_text.as_slice() else {
        panic!("three notes: {losses:?}");
    };
    for loss in [disagrees, untyped, untested] {
        assert!(
            loss.message
                .contains("one reference to a parameter whose kind differs or is not read"),
            "{}",
            loss.message
        );
    }
    let id = |name: &str| named(name).id.as_str().to_owned();
    assert!(
        disagrees.message.starts_with("1 parameters")
            && disagrees
                .message
                .contains("its evaluation over the decoded values disagrees")
            && disagrees.message.ends_with(&format!(": {}", id("D2"))),
        "{}",
        disagrees.message
    );
    assert!(
        untyped.message.starts_with("3 parameters")
            && untyped.message.contains("its kinds do not type")
            && ["D3", "D4", "D8"]
                .into_iter()
                .all(|name| untyped.message.contains(&id(name))),
        "{}",
        untyped.message
    );
    assert!(
        untested.message.starts_with("1 parameters")
            && untested
                .message
                .contains("no value to test its reading against")
            && untested.message.ends_with(&format!(": {}", id("D5"))),
        "{}",
        untested.message
    );
}

#[test]
fn a_reference_in_an_inch_document_states_its_product_in_inches() {
    use crate::design_read::parameters::ParameterValue as Stored;
    use cadmpeg_ir::design::units::UnitSymbol;
    use cadmpeg_ir::scalar::Length;

    let (_, parameters, losses) = parameters_with_readings(
        br#"<Keywords Name="Bracket">
            <Feature Name="Equations" Type="EquationDriven" id="16">
                <Dimension Name="wall">5</Dimension>
            </Feature>
            <Extrusion Name="Boss" Type="BossExtrude" id="7">
                <Dimension Name="D1" Value="5in">"wall"</Dimension>
            </Extrusion>
        </Keywords>"#,
        &[(
            "Boss",
            "D1",
            Stored::Length(Length::new(127.0).unwrap()),
            None,
        )],
        &[],
        Some(UnitSymbol::In),
    );
    let named = |name: &str| {
        parameters
            .iter()
            .find(|parameter| {
                parameter
                    .name
                    .as_ref()
                    .map(cadmpeg_core::text::NonBlankString::as_str)
                    == Some(name)
            })
            .unwrap_or_else(|| panic!("{name}: {parameters:#?}"))
    };
    // 5 inches is the stored 127 mm; the same text read in millimetres
    // would disagree with it.
    assert_eq!(
        named("D1").definition,
        neutral_definition("$0 * 1[in]", &[&named("wall").id])
    );
    assert!(losses.is_empty(), "{losses:?}");
}

#[test]
fn scalars_one_number_apart_state_one_length_and_further_apart_none() {
    use super::super::parameters::NamedScalar;
    use crate::resolved_features::parameter_classes::{StatedParameter, Statement};
    use cadmpeg_ir::design::parameter::ParameterValue;
    use cadmpeg_ir::design::units::{Quantity, UnitSymbol, ValueKind};

    let keywords = br#"<Keywords Name="Bracket">
            <Feature Name="Sketch1" Type="ProfileFeature" id="7">
                <Dimension Name="D1">37.5</Dimension>
                <Dimension Name="D2">37.5</Dimension>
            </Feature>
        </Keywords>"#;
    let shown = |metres| NamedScalar {
        stated: Some(Statement::Parameter(StatedParameter::Length(metres))),
        driving: false,
    };
    // D1's scalars differ in the last bit; D2's by 5e-6 relative, though
    // the display shows both.
    let next = f64::from_bits(0.0375f64.to_bits() + 1);
    let named = [
        ("Sketch1", "D1", shown(0.0375)),
        ("Sketch1", "D1", shown(next)),
        ("Sketch1", "D2", shown(0.0375)),
        ("Sketch1", "D2", shown(0.037_500_2)),
    ];
    let (_, parameters, notes) =
        parameters_with_scalars(keywords, &[], &[], &[], &named, Some(UnitSymbol::Mm), None);
    let parameter = |name: &str| {
        parameters
            .iter()
            .find(|parameter| {
                parameter
                    .name
                    .as_ref()
                    .map(cadmpeg_core::text::NonBlankString::as_str)
                    == Some(name)
            })
            .unwrap_or_else(|| panic!("{name}: {parameters:#?}"))
    };
    let d1 = parameter("D1");
    assert_eq!(d1.kind, Some(ValueKind::Quantity(Quantity::LENGTH)));
    assert!(
        matches!(&d1.value, Some(ParameterValue::Number(value)) if value.get() == 0.0375 * 1000.0),
        "the first counted scalar's value: {d1:#?}"
    );
    let d2 = parameter("D2");
    assert!(d2.value.is_none(), "{d2:#?}");
    let note = note_of(
        &notes,
        crate::loss::SldprtLossCode::DesignParameterValueUnread,
    )
    .expect("D2 is named");
    assert!(
        note.message.contains(&format!(
            "1 whose stored values differ from the display or from each other ({})",
            d2.id.as_str()
        )),
        "{}",
        note.message
    );
}

#[test]
fn a_bare_display_number_states_no_unit() {
    use super::super::parameters::bare_display_number;

    assert_eq!(bare_display_number("14.39"), Some(14.39));
    assert_eq!(bare_display_number("R0.25"), Some(0.25));
    assert_eq!(bare_display_number("<MOD-DIAM>3.7(72t gear)"), Some(3.7));
    assert_eq!(bare_display_number("&lt;MOD-DIAM&gt;12"), Some(12.0));
    assert_eq!(bare_display_number("4X <MOD-DIAM>6"), Some(6.0));
    assert_eq!(bare_display_number("12.5mm"), None);
    assert_eq!(bare_display_number("<MOD-DIAM>12.7mm"), None);
    assert_eq!(bare_display_number("\"wall\" * 2"), None);
    assert_eq!(bare_display_number("17/32\""), None);
}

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
    use crate::design_read::parameters::{Pmi, PmiDimensionSubtype};

    let ir = part_with_history(keywords, &[]);
    let native = crate::test_support::native::load_under(
        ir.native.namespace("sldprt").unwrap(),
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
    let confirmed = if confirmed {
        manager.keys().cloned().collect()
    } else {
        std::collections::HashSet::new()
    };
    let mut decoded = super::super::parameters::Decoded::new(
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
    let timeline = super::super::tree::timeline(&native.feature_histories).unwrap();
    let (parameters, notes, _) = super::super::parameters::Entries::new(
        &native.feature_histories,
        &native.feature_histories,
        &timeline,
    )
    .unwrap()
    .parameters(
        &ir.design.scopes[0].definition,
        &super::super::parameters::Readings {
            decoded,
            length_unit: Some(cadmpeg_ir::design::units::UnitSymbol::Mm),
            length_places: places,
            bound: std::collections::HashMap::new(),
            measured: std::collections::HashMap::new(),
            driven: std::collections::HashSet::new(),
            manager,
            confirmed,
        },
    );
    (parameters, notes)
}

/// The kind and number of the parameter named `name` among `parameters`.
fn kind_and_number(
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
    assert!((number.unwrap() - 44.0).abs() < 1e-9, "{number:?}");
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
    assert!((number.unwrap() - 1.3 / 3.0).abs() < 1e-12, "{number:?}");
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
    assert!((number.unwrap() - 7.823).abs() < 1e-9, "{number:?}");

    let (parameters, notes) = parameters_with_manager(keywords, &manager, true, &[], &[], Some(2));
    let (kind, number) = kind_and_number(&parameters, "D2");
    assert_eq!(kind, Some(ValueKind::Quantity(Quantity::LENGTH)));
    assert!((number.unwrap() - 20.0).abs() < 1e-9, "{number:?}");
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
    use super::super::parameters::NamedScalar;
    use crate::design_read::parameters::ParameterValue as Stored;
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
        assert!((value.unwrap() - number).abs() < 1e-9, "{name}: {value:?}");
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
    assert!((number.unwrap() - 44.0).abs() < 1e-9, "{number:?}");
    let (kind, number) = kind_and_number(&parameters, "D3");
    assert_eq!(kind, Some(ValueKind::Quantity(Quantity::LENGTH)));
    assert!((number.unwrap() - 1.3 / 3.0).abs() < 1e-12, "{number:?}");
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

mod display_rounded;
mod enriched;
mod outside_timeline;

/// An angle dimension whose text is a literal in degrees and whose bound
/// scalar stores the angle caches the stored value, which differs from the
/// literal's exact conversion in its last digits, and a CADIR write carries
/// the record's value.
#[test]
fn a_literal_dimension_caches_the_value_its_bound_scalar_stores() {
    use crate::design_read::parameters::ParameterValue as Stored;
    use crate::records::ArchiveParameterClass;
    use cadmpeg_ir::design::parameter::ParameterValue;
    use cadmpeg_ir::scalar::Angle;

    let stored = 0.785_398_163_397_446_7;
    assert_ne!(stored, 45f64.to_radians());
    let (ir, parameters, _) = parameters_with_readings(
        r#"<Keywords Name="Bracket">
            <Feature Name="Chamfer" Type="Chamfer" id="7">
                <Dimension Name="D1">45°</Dimension>
            </Feature>
        </Keywords>"#
            .as_bytes(),
        &[(
            "Chamfer",
            "D1",
            Stored::Angle(Angle::new(stored).unwrap()),
            Some("scalar-angle"),
        )],
        &[("scalar-angle", ArchiveParameterClass::Angle)],
        None,
    );
    let owner = feature_named(&ir, "Chamfer").id.clone();
    let design = parameters
        .iter()
        .find(|parameter| {
            parameter.owner
                == Some(cadmpeg_ir::design::parameter::ParameterOwner::Feature(
                    owner.clone(),
                ))
        })
        .unwrap()
        .clone();
    assert!(
        matches!(&design.value, Some(ParameterValue::Number(value)) if value.get() == stored),
        "{design:#?}"
    );
}

#[test]
fn equation_loss_distinguishes_refused_cache_from_no_cache() {
    use super::super::parameters::{Decoded, Entries, Readings};
    let ir = part_with_history(
        br#"<Keywords><Feature Name="Equations" Type="EquationDriven" id="7"><Dimension Name="Width">4mm</Dimension><Dimension Name="Cached">Width * 2</Dimension><Dimension Name="Uncached">Width * 3</Dimension></Feature></Keywords>"#,
        &[],
    );
    let native = crate::test_support::native::load_under(
        ir.native.namespace("sldprt").unwrap(),
        cadmpeg_core::decode::ResourceLimits::default(),
        ir.tolerances.linear,
    )
    .unwrap();
    let read = parameter_readings(&native);
    let cached = read
        .iter()
        .find(|parameter| parameter.name == "Cached")
        .unwrap()
        .id
        .clone();
    let uncached = read
        .iter()
        .find(|parameter| parameter.name == "Uncached")
        .unwrap()
        .id
        .clone();
    let timeline = super::super::tree::timeline(&native.feature_histories).unwrap();
    let entries = Entries::new(
        &native.feature_histories,
        &native.feature_histories,
        &timeline,
    )
    .unwrap();
    let decoded = Decoded::new(
        &read,
        &[],
        &crate::resolved_features::assembly::ConfigurationMaps::new(),
    );
    let readings = Readings::new(
        decoded,
        None,
        None,
        std::collections::HashMap::from([(cached.clone(), 0.008)]),
    );
    let (mut parameters, _, _) = entries.parameters(&ir.design.scopes[0].definition, &readings);
    for parameter in &mut parameters {
        if parameter.id == cached || parameter.id == uncached {
            parameter.value = None;
        }
    }
    let losses = entries.uncached_equations(
        &parameters,
        &readings,
        &crate::design_read::ConfigurationValues::default(),
    );
    assert!(losses
        .iter()
        .any(|loss| loss.message.contains(cached.as_str())
            && loss.message.contains("source value whose kind")));
    assert!(losses
        .iter()
        .any(|loss| loss.message.contains(uncached.as_str())
            && loss.message.contains("source does not cache")));
    assert!(!losses
        .iter()
        .any(|loss| loss.message.contains(cached.as_str())
            && loss.message.contains("source does not cache")));
}
