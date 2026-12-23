// SPDX-License-Identifier: Apache-2.0
//! Native thin revolve parameter bindings.

use super::*;
use crate::test_support::design;
use crate::test_support::history::with_history;

fn native_thin_revolve_parameters(kind: &str, class: &str) {
    use cadmpeg_ir::design::options::NativeOption;
    let history = format!(
        r#"<Keywords Name="Part"><Feature Name="Thin" Type="{kind}" id="11">
            <Dimension Name="D1">45deg</Dimension>
            <Dimension Name="D3">0</Dimension>
        </Feature></Keywords>"#
    );
    let mut payload = resolved_feature_classes_with_ids(&[(class, "Thin", 11)]);
    for (name, value) in [
        ("D1", std::f64::consts::FRAC_PI_4),
        ("D3", 0.000_000_25),
        ("D4", 0.0075),
    ] {
        payload.extend([0x04, 0x80, 0xff, 0xfe, 0xff, 2]);
        for unit in name.encode_utf16() {
            payload.extend(unit.to_le_bytes());
        }
        payload.extend([0, 0, 0, 0, 0, 0, 0, 0x40, 0xff, 0xff, 0xff, 0xff, 0, 0]);
        payload.extend(value.to_le_bytes());
        payload.extend([0; 8]);
    }
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        history.as_bytes(),
    ));
    source.extend(make_block(
        0x42,
        "Contents/Config-0-ResolvedFeatures",
        &payload,
    ));
    let result = SldprtCodec
        .decode(
            &mut Cursor::new(native_envelope_fixture(&source)),
            &DecodeOptions::default(),
        )
        .unwrap();
    let ir = result.ir();
    let feature = design::feature(ir, "Thin");
    let FeatureOperation::Revolve(revolve) = &feature.definition.operation else {
        panic!("thin revolve: {:?}", feature.definition.operation)
    };
    // The wall is unread, so the result has no stated form and the wall lengths stay native.
    assert_eq!(revolve.output.body, None);
    let native_options = &revolve.native_options;
    // No stored axis gives the turn sense of a partial turn, so the span does not state the angle.
    assert_eq!(revolve.span, None);
    assert_eq!(
        native_options["sldprt:D1"],
        NativeOption::Angle(Dimension::Parameter(parameter_named(ir, "D1").id.clone()))
    );
    for (name, expected) in [
        ("D1", std::f64::consts::FRAC_PI_4),
        ("D3", 0.00025),
        ("D4", 7.5),
    ] {
        let parameter = parameter_named(ir, name);
        if name != "D1" {
            assert_eq!(
                native_options[format!("sldprt:{name}").as_str()],
                NativeOption::Length(Dimension::Parameter(parameter.id.clone()))
            );
        }
        assert!(matches!(parameter.value,
            Some(cadmpeg_ir::design::parameter::ParameterValue::Number(value))
                if (value.get() - expected).abs() < 1e-12));
    }
    assert!(result.report().losses.iter().any(|loss| {
        loss.code == SldprtLossCode::FeatureThinRevolveRetained.kind()
            && loss.message.contains(feature.id.as_str())
    }));
    assert!(!result.report().losses.iter().any(|loss| {
        loss.code == SldprtLossCode::DesignNativeValueOmitted.kind()
            && loss.message.contains(feature.id.as_str())
    }));
    assert_no_design_findings(ir);
}

#[test]
fn native_thin_revolve_binds_angle_and_wall_lengths() {
    native_thin_revolve_parameters("Revolve-Thin", "moRevolutionThin_c");
}

#[test]
fn native_thin_cut_revolve_binds_angle_and_wall_lengths() {
    native_thin_revolve_parameters("Cut-Revolve-Thin", "moRevCutThin_c");
}

/// A full turn needs no sense: the span states its angle, which is then no native option.
#[test]
fn a_full_thin_revolve_states_its_angle_in_its_span_alone() {
    let source = with_history(
        sldprt_with_body(&triangle_body()),
        br#"<Keywords Name="Part"><Feature Name="Thin" Type="Revolve-Thin" id="11"><Dimension Name="D1">360deg</Dimension></Feature></Keywords>"#,
        &[("moRevolutionThin_c", "Thin", 11)],
    );
    let result = SldprtCodec
        .decode(
            &mut Cursor::new(native_envelope_fixture(&source)),
            &DecodeOptions::default(),
        )
        .unwrap();
    let feature = design::feature(result.ir(), "Thin");
    let FeatureOperation::Revolve(revolve) = &feature.definition.operation else {
        panic!("thin revolve: {:?}", feature.definition.operation)
    };
    assert!(revolve.span.is_some());
    assert!(!revolve.native_options.contains_key("sldprt:D1"));
}
