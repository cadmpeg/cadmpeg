// SPDX-License-Identifier: Apache-2.0
//! Angular bounds and sense of revolution properties.

use std::io::Cursor;

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::options::{Boolean, BooleanOp};
use cadmpeg_ir::design::parameter::ParameterValue;
use cadmpeg_ir::{Codec, DecodeOptions};

use crate::test_support::test_archive::archive;
use crate::FcstdCodec;

const EPS_PROPERTY_ANGLE: f64 = 1.0e-12;

#[test]
fn revolve_and_groove_keep_reversed_axis_and_each_side() {
    for kind in ["PartDesign::Revolution", "PartDesign::Groove"] {
        for reversed in [false, true] {
            for (mode, midplane, first, second, admitted) in [
                (0, false, 270, 0, true),
                (0, true, 180, 0, true),
                (0, false, 360, 60, true),
                (0, false, 361, 0, false),
                (0, false, 0, 0, false),
                (0, false, -90, 0, false),
                (1, false, 90, 45, true),
                (1, true, 90, 45, true),
                (2, false, 90, 45, true),
                (2, true, 90, 45, true),
                (3, false, 90, 45, true),
                (3, true, 90, 45, true),
                (4, false, 90, 45, true),
                (4, false, 270, 90, true),
                (4, false, 270, 91, false),
                (4, false, 90, -45, false),
                (4, false, 90, 0, false),
                (4, true, 90, 45, false),
                (5, false, 90, 45, false),
            ] {
                let document = format!(
                    r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2"><Object type="Sketcher::SketchObject" name="Sketch"/><Object type="{kind}" name="Sweep"/></Objects>
<ObjectData Count="2"><Object name="Sketch"><Properties Count="0"/></Object>
<Object name="Sweep"><Properties Count="10">
<Property name="Profile" type="App::PropertyLink"><Link value="Sketch"/></Property>
<Property name="Base" type="App::PropertyVector"><PropertyVector valueX="1" valueY="2" valueZ="3"/></Property>
<Property name="Axis" type="App::PropertyVector"><PropertyVector valueX="0" valueY="0" valueZ="2"/></Property>
<Property name="Type" type="App::PropertyEnumeration"><Integer value="{mode}"/></Property>
<Property name="Angle" type="App::PropertyAngle"><Float value="{first}"/></Property>
<Property name="Angle2" type="App::PropertyAngle"><Float value="{second}"/></Property>
<Property name="Midplane" type="App::PropertyBool"><Bool value="{midplane}"/></Property>
<Property name="Reversed" type="App::PropertyBool"><Bool value="{reversed}"/></Property>
<Property name="ReferenceAxis" type="App::PropertyLinkSub"><LinkSub value="Sketch" count="1"><Sub value="V_Axis"/></LinkSub></Property>
<Property name="UpToFace" type="App::PropertyLinkSub"><LinkSub value="Sketch" count="1"><Sub value="Face1"/></LinkSub></Property>
</Properties></Object></ObjectData></Document>"#
                );
                let result = FcstdCodec
                    .decode(
                        &mut Cursor::new(archive(&document)),
                        &DecodeOptions::default(),
                    )
                    .expect("angular property decode");
                let feature = result
                    .ir()
                    .design
                    .features
                    .iter()
                    .find(|feature| crate::test_support::of_object(feature, "Sweep"))
                    .unwrap();
                let operation = &feature.definition.operation;
                if !admitted {
                    assert!(matches!(operation, FeatureOperation::Native { .. }));
                    assert!(
                        result
                            .report()
                            .losses
                            .iter()
                            .any(|loss| loss.code.local_code()
                                == "feature.revolution-not-transferred")
                    );
                    continue;
                }
                assert!(crate::test_support::non_component_losses(result.report()).is_empty());
                let FeatureOperation::Revolve(revolve) = operation else {
                    panic!("revolve")
                };
                let expected_boolean = if kind.ends_with("Groove") {
                    BooleanOp::Cut
                } else {
                    BooleanOp::Join
                };
                assert!(
                    matches!(&revolve.output.boolean, Some(Boolean::Apply { op, .. }) if *op == expected_boolean)
                );
                let axis = revolve.axis.as_ref().expect("axis");
                let resolved = axis.resolved.as_ref().unwrap();
                assert_eq!(
                    resolved.direction.as_raw().z,
                    if reversed { -1.0 } else { 1.0 }
                );
                assert_eq!(
                    resolved.origin.get(),
                    cadmpeg_ir::math::Point3::new(1.0, 2.0, 3.0)
                );
                assert!(!axis.inputs.is_empty());
                let angle = |dimension: &Dimension<cadmpeg_ir::scalar::Angle>| match dimension {
                    Dimension::Literal(value) => value.get(),
                    Dimension::Parameter(id) | Dimension::Negated(id) => {
                        let parameter = result
                            .ir()
                            .design
                            .parameters
                            .iter()
                            .find(|parameter| &parameter.id == id)
                            .unwrap();
                        let Some(ParameterValue::Number(value)) = &parameter.value else {
                            panic!("angle parameter")
                        };
                        if matches!(dimension, Dimension::Negated(_)) {
                            -value.get()
                        } else {
                            value.get()
                        }
                    }
                };
                let amount = |limit: &Limit<cadmpeg_ir::scalar::Angle>, degrees: i32| {
                    let Limit::Amount(value) = limit else {
                        panic!("angle limit")
                    };
                    assert!(
                        (angle(value) - f64::from(degrees).to_radians()).abs() < EPS_PROPERTY_ANGLE
                    );
                };
                let span = revolve.span.as_ref().unwrap();
                match (mode, midplane, span) {
                    (
                        0,
                        true,
                        Span::Symmetric {
                            amount: Some(value),
                            ..
                        },
                    ) => assert!(
                        (angle(value) - f64::from(first).to_radians()).abs() < EPS_PROPERTY_ANGLE
                    ),
                    (0, false, Span::Between { end, .. }) => amount(end, first),
                    (1, false, Span::Between { end, .. }) if kind.ends_with("Groove") => {
                        assert!(matches!(end.as_ref(), Limit::ThroughAll));
                    }
                    (
                        1,
                        true,
                        Span::Symmetric {
                            amount: None,
                            measure: None,
                            limit: Some(limit),
                        },
                    ) if kind.ends_with("Groove") => {
                        assert!(matches!(limit.as_ref(), Limit::ThroughAll));
                    }
                    (1, false, Span::Between { end, .. }) => {
                        assert!(matches!(end.as_ref(), Limit::Last));
                    }
                    (
                        1,
                        true,
                        Span::Symmetric {
                            amount: None,
                            measure: None,
                            limit: Some(limit),
                        },
                    ) => {
                        assert!(matches!(limit.as_ref(), Limit::Last));
                    }
                    (2, false, Span::Between { end, .. }) => {
                        assert!(matches!(end.as_ref(), Limit::Next));
                    }
                    (
                        2,
                        true,
                        Span::Symmetric {
                            amount: None,
                            measure: None,
                            limit: Some(limit),
                        },
                    ) => {
                        assert!(matches!(limit.as_ref(), Limit::Next));
                    }
                    (3, false, Span::Between { end, .. }) => {
                        assert!(matches!(end.as_ref(), Limit::ToGeometry { .. }));
                    }
                    (
                        3,
                        true,
                        Span::Symmetric {
                            amount: None,
                            measure: None,
                            limit: Some(limit),
                        },
                    ) => {
                        assert!(matches!(limit.as_ref(), Limit::ToGeometry { .. }));
                    }
                    (4, false, Span::Between { start, end }) => {
                        amount(end, first);
                        amount(start, second);
                    }
                    _ => panic!("unexpected span {mode} {midplane}: {span:?}"),
                }
            }
        }
    }
}

#[test]
fn named_revolve_axis_states_coincident_whole_role() {
    use cadmpeg_ir::design::construction::{InputRole, Relation, Subject};
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2"><Object type="Sketcher::SketchObject" name="Sketch"/><Object type="PartDesign::Revolution" name="Sweep"/></Objects>
<ObjectData Count="2"><Object name="Sketch"><Properties Count="1">
<Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property>
</Properties></Object>
<Object name="Sweep"><Properties Count="7">
<Property name="Profile" type="App::PropertyLink"><Link value="Sketch"/></Property>
<Property name="Base" type="App::PropertyVector"><PropertyVector valueX="0" valueY="0" valueZ="0"/></Property>
<Property name="Axis" type="App::PropertyVector"><PropertyVector valueX="0" valueY="1" valueZ="0"/></Property>
<Property name="Type" type="App::PropertyEnumeration"><Integer value="0"/></Property>
<Property name="Angle" type="App::PropertyAngle"><Float value="90"/></Property>
<Property name="Reversed" type="App::PropertyBool"><Bool value="false"/></Property>
<Property name="ReferenceAxis" type="App::PropertyLinkSub"><LinkSub value="Sketch" count="1"><Sub value="V_Axis"/></LinkSub></Property>
</Properties></Object></ObjectData></Document>"#;
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("decode");
    let feature = result
        .ir()
        .design
        .features
        .iter()
        .find(|f| crate::test_support::of_object(f, "Sweep"))
        .unwrap();
    let FeatureOperation::Revolve(revolve) = &feature.definition.operation else {
        panic!("expected revolve")
    };
    let axis = revolve.axis.as_ref().expect("axis");
    assert_eq!(
        axis.inputs[0].role,
        Some(InputRole {
            subject: Subject::Whole,
            relation: Relation::Coincident,
        })
    );
}
