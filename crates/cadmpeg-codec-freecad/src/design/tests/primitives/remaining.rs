// SPDX-License-Identifier: Apache-2.0

use super::*;

const EPS_PARAMETER_VALUE: f64 = 1.0e-12;

#[test]
fn transfers_remaining_partdesign_analytic_primitives() {
    use cadmpeg_ir::design::feature::FeatureOperation as Operation;
    use cadmpeg_ir::design::ops::swept::PrimitiveShape;
    use cadmpeg_ir::design::options::{Boolean, BooleanOp};
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="3">
 <Object type="PartDesign::AdditiveEllipsoid" name="Ellipsoid" id="1"/>
 <Object type="PartDesign::SubtractivePrism" name="Prism" id="2"/>
 <Object type="PartDesign::AdditiveWedge" name="Wedge" id="3"/>
</Objects>
<ObjectData Count="3">
 <Object name="Ellipsoid"><Properties Count="6">
  <Property name="Radius1" type="App::PropertyLength"><Float value="3"/></Property><Property name="Radius2" type="App::PropertyLength"><Float value="5"/></Property><Property name="Radius3" type="App::PropertyLength"><Float value="0"/></Property>
  <Property name="Angle1" type="App::PropertyAngle"><Float value="-45"/></Property><Property name="Angle2" type="App::PropertyAngle"><Float value="60"/></Property><Property name="Angle3" type="App::PropertyAngle"><Float value="270"/></Property>
 </Properties></Object>
 <Object name="Prism"><Properties Count="3"><Property name="Polygon" type="App::PropertyIntegerConstraint"><Integer value="7"/></Property><Property name="Circumradius" type="App::PropertyLength"><Float value="4"/></Property><Property name="Height" type="App::PropertyLength"><Float value="9"/></Property></Properties></Object>
 <Object name="Wedge"><Properties Count="10">
  <Property name="Xmin" type="App::PropertyDistance"><Float value="-2"/></Property><Property name="Ymin" type="App::PropertyDistance"><Float value="-1"/></Property><Property name="Zmin" type="App::PropertyDistance"><Float value="0"/></Property><Property name="X2min" type="App::PropertyDistance"><Float value="1"/></Property><Property name="Z2min" type="App::PropertyDistance"><Float value="2"/></Property>
  <Property name="Xmax" type="App::PropertyDistance"><Float value="8"/></Property><Property name="Ymax" type="App::PropertyDistance"><Float value="6"/></Property><Property name="Zmax" type="App::PropertyDistance"><Float value="10"/></Property><Property name="X2max" type="App::PropertyDistance"><Float value="7"/></Property><Property name="Z2max" type="App::PropertyDistance"><Float value="8"/></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("remaining primitives");
    let feature = |name: &str| {
        result
            .ir()
            .design
            .features
            .iter()
            .find(|feature| crate::test_support::of_object(feature, name))
            .unwrap()
    };
    for (name, expected) in [
        ("Ellipsoid", BooleanOp::Join),
        ("Prism", BooleanOp::Cut),
        ("Wedge", BooleanOp::Join),
    ] {
        let Operation::Primitive(primitive) = &feature(name).definition.operation else {
            panic!("{name}")
        };
        assert!(
            matches!(&primitive.output.boolean, Some(Boolean::Apply { op, .. }) if *op == expected)
        );
        assert!(matches!(
            (name, &primitive.shape),
            ("Ellipsoid", PrimitiveShape::Ellipsoid { .. })
                | ("Prism", PrimitiveShape::Prism { .. })
                | ("Wedge", PrimitiveShape::Wedge { .. })
        ));
    }
    let Operation::Primitive(ellipsoid) = &feature("Ellipsoid").definition.operation else {
        panic!("unexpected branch")
    };
    let PrimitiveShape::Ellipsoid { radii, .. } = &ellipsoid.shape else {
        panic!("unexpected branch")
    };
    assert_eq!(radii[0], radii[1]);
    for (owner, name, expected) in [
        ("Ellipsoid", "Radius1", 3.0),
        ("Ellipsoid", "Radius2", 5.0),
        ("Prism", "Circumradius", 4.0),
        ("Prism", "Height", 9.0),
        ("Wedge", "Xmin", -2.0),
        ("Wedge", "Ymax", 6.0),
    ] {
        assert!(result.ir().design.parameters.iter().any(|parameter| parameter.owner == Some(cadmpeg_ir::design::parameter::ParameterOwner::Feature(feature(owner).id.clone())) && parameter.name.as_ref().is_some_and(|actual| actual.as_str() == name) && matches!(&parameter.value, Some(cadmpeg_ir::design::parameter::ParameterValue::Number(value)) if (value.get() - expected).abs() < EPS_PARAMETER_VALUE)), "{owner}.{name}");
    }
    assert!(result
        .ir()
        .design
        .parameters
        .iter()
        .any(|parameter| parameter.owner
            == Some(cadmpeg_ir::design::parameter::ParameterOwner::Feature(
                feature("Prism").id.clone()
            ))
            && parameter
                .name
                .as_ref()
                .is_some_and(|name| name.as_str() == "Polygon")
            && matches!(
                parameter.value,
                Some(cadmpeg_ir::design::parameter::ParameterValue::Integer(7))
            )));
    assert_eq!(result.report().losses.len(), 3);
    assert!(result
        .report()
        .losses
        .iter()
        .all(|loss| loss.code.local_code() == "feature.primitive-placement-unresolved"));
}

#[test]
fn rejects_nested_and_duplicate_design_scalar_and_vector_roots() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2">
 <Object type="Part::Box" name="Box" id="1"/>
 <Object type="Part::Revolution" name="Revolution" id="2"/>
</Objects>
<ObjectData Count="2">
 <Object name="Box"><Properties Count="3">
  <Property name="Length" type="App::PropertyLength"><Wrapper><Float value="99"/></Wrapper><Float value="1"/></Property>
  <Property name="Width" type="App::PropertyLength"><Float value="2"/><Float value="3"/></Property>
  <Property name="Height" type="App::PropertyLength"><Float value="4"/></Property>
 </Properties></Object>
 <Object name="Revolution"><Properties Count="2">
  <Property name="Axis" type="App::PropertyVector"><Wrapper><PropertyVector valueX="0" valueY="9" valueZ="0"/></Wrapper><PropertyVector valueX="0" valueY="1" valueZ="0"/></Property>
  <Property name="Angle" type="App::PropertyAngle"><Float value="90"/></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("native fallback for misframed design values");
    for name in ["Box", "Revolution"] {
        let feature = result
            .ir()
            .design
            .features
            .iter()
            .find(|feature| crate::test_support::of_object(feature, name))
            .unwrap();
        assert!(matches!(
            feature.definition.operation,
            cadmpeg_ir::design::feature::FeatureOperation::Native { .. }
        ));
    }
}

#[test]
fn distinguishes_absent_and_malformed_partdesign_revolution_type() {
    for (type_property, expected_native) in [
        ("", false),
        (
            r#"<Property name="Type" type="App::PropertyEnumeration"><Integer value="bad"/></Property>"#,
            true,
        ),
        (
            r#"<Property name="Type" type="App::PropertyString"><String value="4"/></Property>"#,
            true,
        ),
        (
            r#"<Property name="Type" type="App::PropertyEnumeration"><Wrapper><Integer value="0"/></Wrapper></Property>"#,
            true,
        ),
        (
            r#"<Property name="Type" type="App::PropertyEnumeration"><Integer value="0"/><Integer value="1"/></Property>"#,
            true,
        ),
        (
            r#"<Property name="Type" type="App::PropertyEnumeration"><Integer value="-1"/></Property>"#,
            true,
        ),
        (
            r#"<Property name="Type" type="App::PropertyEnumeration"><Integer value="99"/></Property>"#,
            true,
        ),
    ] {
        use cadmpeg_ir::design::feature::FeatureOperation as Operation;
        use cadmpeg_ir::design::ops::shared::{Limit, Span};
        let property_count = if type_property.is_empty() { 5 } else { 6 };
        let document = format!(
            r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2"><Object type="Sketcher::SketchObject" name="Sketch"/><Object type="PartDesign::Revolution" name="Revolution"/></Objects>
<ObjectData Count="2">
<Object name="Sketch"><Properties Count="0"/></Object>
<Object name="Revolution"><Properties Count="{property_count}"><Property name="Profile" type="App::PropertyLink"><Link value="Sketch"/></Property><Property name="Base" type="App::PropertyVector"><PropertyVector valueX="0" valueY="0" valueZ="0"/></Property><Property name="Axis" type="App::PropertyVector"><PropertyVector valueX="0" valueY="1" valueZ="0"/></Property>{type_property}<Property name="Angle" type="App::PropertyAngle"><Float value="90"/></Property><Property name="Angle2" type="App::PropertyAngle"><Float value="30"/></Property></Properties></Object>
</ObjectData></Document>"#
        );
        let result = FcstdCodec
            .decode(
                &mut Cursor::new(archive(&document)),
                &DecodeOptions::default(),
            )
            .expect("PartDesign revolution selector");
        let feature = result
            .ir()
            .design
            .features
            .iter()
            .find(|feature| crate::test_support::of_object(feature, "Revolution"))
            .unwrap();
        if expected_native {
            assert!(
                matches!(&feature.definition.operation, Operation::Native { kind, .. } if kind.as_str() == "fcstd:PartDesign::Revolution")
            );
        } else {
            assert!(
                matches!(&feature.definition.operation, Operation::Revolve(revolve) if matches!(&revolve.span, Some(Span::Between { end, .. }) if matches!(end.as_ref(), Limit::Amount(_))))
            );
        }
        assert_valid_document(result.ir());
    }
}
