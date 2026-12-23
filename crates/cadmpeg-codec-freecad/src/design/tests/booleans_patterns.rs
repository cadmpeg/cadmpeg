// SPDX-License-Identifier: Apache-2.0
//! Design booleans-patterns transfer unit tests.

use crate::native::{PropertyBody, PropertyFamily, PropertyRecord, RetainedXml};
use crate::test_support::test_archive::{archive, archive_entries, assert_valid_document};
use crate::{test_support::non_placement_losses, FcstdCodec};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::{Codec, DecodeOptions};
use std::io::Cursor;

const EPS_PARAMETER_VALUE: f64 = 1.0e-12;

const EPS_PATTERN_ANGLE: f64 = 1.0e-12;

fn pattern_scalar(name: &str, value: f64) -> PropertyRecord {
    let xml = format!("<Property><Float value=\"{value}\"/></Property>");
    PropertyRecord {
        id: name.to_owned(),
        owner: "Pattern".to_owned(),
        name: name.to_owned(),
        type_name: "App::PropertyLength".to_owned(),
        family: PropertyFamily::Quantity,
        status: None,
        body: PropertyBody::Persisted {
            values: Vec::new(),
            links: Vec::new(),
            side_entries: Vec::new(),
            dynamic: None,
        },
        order: 0,
        xml: RetainedXml::from_text(xml, 0).expect("test scalar XML"),
    }
}

#[test]
fn an_extent_is_held_as_it_is_stored() {
    let length = pattern_scalar("Length", 12.0);
    let properties = [&length];
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, _) = DecodeContext::from_root_bytes(&[0], &arena, &policy).expect("context");
    let spacing = crate::design::pattern::read_spacing(
        &ctx,
        &properties,
        ("Length", ""),
        4,
        0,
        &std::collections::HashMap::new(),
    )
    .expect("read the pattern spacing")
    .expect("uniform spacing");
    let extent = cadmpeg_ir::scalar::FiniteReal::new(12.0).unwrap();
    assert_eq!(spacing, crate::design::pattern::ReadSpacing::Extent(extent));
}

#[test]
fn transfers_ordered_part_boolean_operands_and_infers_dependencies() {
    use cadmpeg_ir::design::feature::FeatureOperation as Operation;
    use cadmpeg_ir::design::options::BooleanOp;
    use cadmpeg_ir::design::selection::{PickTarget, Picks};
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="5">
 <Object type="Part::Box" name="A" id="1"/>
 <Object type="Part::Box" name="B" id="2"/>
 <Object type="Part::Box" name="C" id="3"/>
 <Object type="Part::Cut" name="Cut" id="4"/>
 <Object type="Part::MultiFuse" name="Fuse" id="5"/>
</Objects>
<ObjectData Count="5">
 <Object name="A"><Properties Count="3"><Property name="Length" type="App::PropertyLength"><Float value="1"/></Property><Property name="Width" type="App::PropertyLength"><Float value="1"/></Property><Property name="Height" type="App::PropertyLength"><Float value="1"/></Property></Properties></Object>
 <Object name="B"><Properties Count="3"><Property name="Length" type="App::PropertyLength"><Float value="1"/></Property><Property name="Width" type="App::PropertyLength"><Float value="1"/></Property><Property name="Height" type="App::PropertyLength"><Float value="1"/></Property></Properties></Object>
 <Object name="C"><Properties Count="3"><Property name="Length" type="App::PropertyLength"><Float value="1"/></Property><Property name="Width" type="App::PropertyLength"><Float value="1"/></Property><Property name="Height" type="App::PropertyLength"><Float value="1"/></Property></Properties></Object>
 <Object name="Cut"><Properties Count="2"><Property name="Base" type="App::PropertyLink"><Link value="A"/></Property><Property name="Tool" type="App::PropertyLink"><Link value="B"/></Property></Properties></Object>
 <Object name="Fuse"><Properties Count="1"><Property name="Shapes" type="App::PropertyLinkList"><LinkList count="2"><Link value="Cut"/><Link value="C"/></LinkList></Property></Properties></Object>
</ObjectData></Document>"#;
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("Part booleans");
    let feature = |name: &str| {
        result
            .ir()
            .design
            .features
            .iter()
            .find(|feature| crate::test_support::of_object(feature, name))
            .unwrap()
    };
    for (name, op, target, tools) in [
        ("Cut", BooleanOp::Cut, Some("A"), vec!["B"]),
        ("Fuse", BooleanOp::Join, None, vec!["Cut", "C"]),
    ] {
        let Operation::Combine(combine) = &feature(name).definition.operation else {
            panic!("{name}")
        };
        assert_eq!(combine.op, Some(op));
        if let Some(target) = target {
            let Picks::Named(picks) = &combine.target.as_ref().unwrap().picks else {
                panic!("target")
            };
            assert!(
                matches!(&picks.as_slice()[0].target, PickTarget::FeatureResult(id) if id == &feature(target).id)
            );
        } else {
            assert!(combine.target.is_none());
        }
        let Picks::Named(picks) = &combine.tools.picks else {
            panic!("tools")
        };
        assert_eq!(picks.as_slice().len(), tools.len());
        for (pick, name) in picks.as_slice().iter().zip(tools) {
            assert!(
                matches!(&pick.target, PickTarget::FeatureResult(id) if id == &feature(name).id)
            );
        }
    }
    assert!(non_placement_losses(result.report()).is_empty());
}

#[test]
pub(crate) fn transfers_partdesign_boolean_base_and_group_rules() {
    use cadmpeg_ir::design::feature::FeatureOperation as Operation;
    use cadmpeg_ir::design::options::BooleanOp;
    use cadmpeg_ir::design::selection::{PickTarget, Picks};
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="5">
 <Object type="Part::Box" name="A" id="1"/><Object type="Part::Box" name="B" id="2"/><Object type="Part::Box" name="C" id="3"/>
 <Object type="PartDesign::Boolean" name="Fuse" id="4"/><Object type="PartDesign::Boolean" name="Cut" id="5"/>
</Objects>
<ObjectData Count="5">
 <Object name="A"><Properties Count="3"><Property name="Length" type="App::PropertyLength"><Float value="1"/></Property><Property name="Width" type="App::PropertyLength"><Float value="1"/></Property><Property name="Height" type="App::PropertyLength"><Float value="1"/></Property></Properties></Object>
 <Object name="B"><Properties Count="3"><Property name="Length" type="App::PropertyLength"><Float value="1"/></Property><Property name="Width" type="App::PropertyLength"><Float value="1"/></Property><Property name="Height" type="App::PropertyLength"><Float value="1"/></Property></Properties></Object>
 <Object name="C"><Properties Count="3"><Property name="Length" type="App::PropertyLength"><Float value="1"/></Property><Property name="Width" type="App::PropertyLength"><Float value="1"/></Property><Property name="Height" type="App::PropertyLength"><Float value="1"/></Property></Properties></Object>
 <Object name="Fuse"><Properties Count="2"><Property name="Type" type="App::PropertyEnumeration"><Integer value="0"/></Property><Property name="Group" type="App::PropertyLinkList"><LinkList count="3"><Link value="A"/><Link value="B"/><Link value="C"/></LinkList></Property></Properties></Object>
 <Object name="Cut"><Properties Count="3"><Property name="Type" type="App::PropertyEnumeration"><Integer value="1"/></Property><Property name="BaseFeature" type="App::PropertyLink"><Link value="A"/></Property><Property name="Group" type="App::PropertyLinkList"><LinkList count="2"><Link value="B"/><Link value="C"/></LinkList></Property></Properties></Object>
</ObjectData></Document>"#;
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("PartDesign booleans");
    let feature = |name: &str| {
        result
            .ir()
            .design
            .features
            .iter()
            .find(|feature| crate::test_support::of_object(feature, name))
            .unwrap()
    };
    for (name, op, target, tools) in [
        ("Fuse", BooleanOp::Join, "C", vec!["A", "B"]),
        ("Cut", BooleanOp::Cut, "A", vec!["B", "C"]),
    ] {
        let Operation::Combine(combine) = &feature(name).definition.operation else {
            panic!("{name}")
        };
        assert_eq!(combine.op, Some(op));
        let Picks::Named(picks) = &combine.target.as_ref().unwrap().picks else {
            panic!("target")
        };
        assert!(
            matches!(&picks.as_slice()[0].target, PickTarget::FeatureResult(id) if id == &feature(target).id)
        );
        let Picks::Named(picks) = &combine.tools.picks else {
            panic!("tools")
        };
        assert_eq!(picks.as_slice().len(), tools.len());
        for (pick, name) in picks.as_slice().iter().zip(tools) {
            assert!(
                matches!(&pick.target, PickTarget::FeatureResult(id) if id == &feature(name).id)
            );
        }
    }
    assert!(non_placement_losses(result.report()).is_empty());
}

#[test]
fn distinguishes_absent_and_malformed_partdesign_boolean_type() {
    for (type_property, expected_native) in [
        ("", false),
        (
            r#"<Property name="Type" type="App::PropertyEnumeration"><Integer value="bad"/></Property>"#,
            true,
        ),
        (
            r#"<Property name="Type" type="App::PropertyString"><String value="1"/></Property>"#,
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
        let property_count = if type_property.is_empty() { 2 } else { 3 };
        let document = format!(
            r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="3"><Object type="Part::Box" name="A"/><Object type="Part::Box" name="B"/><Object type="PartDesign::Boolean" name="Boolean"/></Objects>
<ObjectData Count="3">
<Object name="A"><Properties Count="3"><Property name="Length" type="App::PropertyLength"><Float value="1"/></Property><Property name="Width" type="App::PropertyLength"><Float value="1"/></Property><Property name="Height" type="App::PropertyLength"><Float value="1"/></Property></Properties></Object>
<Object name="B"><Properties Count="3"><Property name="Length" type="App::PropertyLength"><Float value="1"/></Property><Property name="Width" type="App::PropertyLength"><Float value="1"/></Property><Property name="Height" type="App::PropertyLength"><Float value="1"/></Property></Properties></Object>
<Object name="Boolean"><Properties Count="{property_count}">{type_property}<Property name="Group" type="App::PropertyLinkList"><LinkList count="2"><Link value="A"/><Link value="B"/></LinkList></Property><Property name="Shape" type="Part::PropertyPartShape"><Part file="Boolean.Shape.brp"/></Property></Properties></Object>
</ObjectData></Document>"#
        );
        let brep = b"CASCADE Topology V1, (c) Matra-Datavision\nLocations 0\nCurve2ds 0\nCurves 0\nPolygon3D 0\nPolygonOnTriangulations 0\nSurfaces 0\nTriangulations 0\nTShapes 0\n*";
        let result = FcstdCodec
            .decode(
                &mut Cursor::new(archive_entries(&[
                    ("Document.xml", document.as_bytes()),
                    ("Boolean.Shape.brp", brep),
                ])),
                &DecodeOptions::default(),
            )
            .expect("PartDesign boolean selector");
        let definition = &result
            .ir()
            .design
            .features
            .iter()
            .find(|feature| crate::test_support::of_object(feature, "Boolean"))
            .expect("Boolean feature")
            .definition
            .operation;
        if expected_native {
            assert!(
                matches!(definition, cadmpeg_ir::design::feature::FeatureOperation::Native { kind, .. } if kind.as_str() == "fcstd:PartDesign::Boolean")
            );
        } else {
            assert!(
                matches!(definition, cadmpeg_ir::design::feature::FeatureOperation::Combine(combine) if combine.op == Some(cadmpeg_ir::design::options::BooleanOp::Join))
            );
        }
        assert_valid_document(result.ir());
    }
}

#[test]
pub(crate) fn transfers_uniform_irregular_and_two_axis_patterns() {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::feature::FeatureOperation as Operation;
    use cadmpeg_ir::design::ops::body::PatternSeeds;
    use cadmpeg_ir::design::ops::shared::{PatternLayout, Spacing};
    use cadmpeg_ir::design::selection::{PickTarget, Picks};
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="6">
 <Object type="PartDesign::LinearPattern" name="Uniform" id="2"/>
 <Object type="PartDesign::LinearPattern" name="Custom" id="3"/>
 <Object type="PartDesign::LinearPattern" name="TwoAxis" id="4"/>
 <Object type="PartDesign::PolarPattern" name="PolarCustom" id="5"/>
 <Object type="PartDesign::LinearPattern" name="NativeDirection" id="6"/>
 <Object type="PartDesign::Feature" name="Seed" id="1"/>
</Objects>
<ObjectData Count="6">
 <Object name="Seed"><Properties Count="0"/></Object>
 <Object name="Uniform"><Properties Count="7">
  <Property name="Originals" type="App::PropertyLinkList"><LinkList count="1"><Link value="Seed"/></LinkList></Property>
  <Property name="Direction" type="App::PropertyVector"><PropertyVector valueX="0" valueY="-1" valueZ="0"/></Property>
  <Property name="Reversed" type="App::PropertyBool"><Bool value="true"/></Property>
  <Property name="Mode" type="App::PropertyEnumeration"><Integer value="0"/></Property>
  <Property name="Length" type="App::PropertyLength"><Float value="12"/></Property>
  <Property name="Occurrences" type="App::PropertyInteger"><Integer value="4"/></Property>
  <Property name="Occurrences2" type="App::PropertyIntegerConstraint"><Integer value="1"/></Property>
 </Properties></Object>
 <Object name="Custom"><Properties Count="6">
  <Property name="Originals" type="App::PropertyLinkList"><LinkList count="1"><Link value="Seed"/></LinkList></Property>
  <Property name="Direction" type="App::PropertyVector"><PropertyVector valueX="1" valueY="0" valueZ="0"/></Property>
  <Property name="Mode" type="App::PropertyEnumeration"><Integer value="1"/></Property>
  <Property name="Offset" type="App::PropertyLength"><Float value="5"/></Property>
  <Property name="Occurrences" type="App::PropertyInteger"><Integer value="3"/></Property>
  <Property name="Spacings" type="App::PropertyFloatList"><FloatList file="CustomSpacings"/></Property>
 </Properties></Object>
 <Object name="TwoAxis"><Properties Count="11">
  <Property name="Originals" type="App::PropertyLinkList"><LinkList count="1"><Link value="Seed"/></LinkList></Property>
  <Property name="Direction" type="App::PropertyVector"><PropertyVector valueX="1" valueY="0" valueZ="0"/></Property>
  <Property name="Mode" type="App::PropertyEnumeration"><Integer value="0"/></Property>
  <Property name="Length" type="App::PropertyLength"><Float value="4"/></Property>
  <Property name="Occurrences" type="App::PropertyInteger"><Integer value="3"/></Property>
  <Property name="Direction2" type="App::PropertyVector"><PropertyVector valueX="0" valueY="1" valueZ="0"/></Property>
  <Property name="Reversed2" type="App::PropertyBool"><Bool value="true"/></Property>
  <Property name="Mode2" type="App::PropertyEnumeration"><Integer value="1"/></Property>
  <Property name="Offset2" type="App::PropertyLength"><Float value="3"/></Property>
  <Property name="Occurrences2" type="App::PropertyIntegerConstraint"><Integer value="3"/></Property>
  <Property name="SpacingPattern2" type="App::PropertyFloatList"><FloatList file="TwoAxisSpacingPattern2"/></Property>
 </Properties></Object>
 <Object name="PolarCustom"><Properties Count="7">
  <Property name="Originals" type="App::PropertyLinkList"><LinkList count="1"><Link value="Seed"/></LinkList></Property>
  <Property name="Axis" type="App::PropertyVector"><PropertyVector valueX="0" valueY="0" valueZ="1"/></Property>
  <Property name="Mode" type="App::PropertyEnumeration"><Integer value="1"/></Property>
  <Property name="Offset" type="App::PropertyAngle"><Float value="30"/></Property>
  <Property name="Occurrences" type="App::PropertyInteger"><Integer value="4"/></Property>
  <Property name="Spacings" type="App::PropertyFloatList"><FloatList file="PolarSpacings"/></Property>
  <Property name="SpacingPattern" type="App::PropertyFloatList"><FloatList file="PolarSpacingPattern"/></Property>
 </Properties></Object>
 <Object name="NativeDirection"><Properties Count="4">
  <Property name="Originals" type="App::PropertyLinkList"><LinkList count="1"><Link value="Seed"/></LinkList></Property>
  <Property name="Direction" type="App::PropertyLinkSub"><LinkSub value="Seed" count="1"><Sub value="Edge1"/></LinkSub></Property>
  <Property name="Length" type="App::PropertyLength"><Float value="8"/></Property>
  <Property name="Occurrences" type="App::PropertyInteger"><Integer value="3"/></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let float_list = |values: &[f64]| {
        let mut bytes = Vec::with_capacity(4 + values.len() * 8);
        bytes.extend_from_slice(
            &(u32::try_from(values.len()).expect("fixture value fits u32")).to_le_bytes(),
        );
        for value in values {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        bytes
    };
    let custom_spacings = float_list(&[2.0, 7.0]);
    let two_axis_spacing_pattern = float_list(&[1.0, 4.0]);
    let polar_spacings = float_list(&[-1.0, -1.0, -1.0]);
    let polar_spacing_pattern = float_list(&[10.0, 20.0]);
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive_entries(&[
                ("Document.xml", document.as_bytes()),
                ("CustomSpacings", &custom_spacings),
                ("TwoAxisSpacingPattern2", &two_axis_spacing_pattern),
                ("PolarSpacings", &polar_spacings),
                ("PolarSpacingPattern", &polar_spacing_pattern),
            ])),
            &DecodeOptions::default(),
        )
        .expect("linear patterns");
    let feature = |name: &str| {
        result
            .ir()
            .design
            .features
            .iter()
            .find(|feature| crate::test_support::of_object(feature, name))
            .unwrap()
    };
    assert!(matches!(
        feature("Seed").definition.operation,
        Operation::Stored { .. }
    ));
    let pattern = |name: &str| {
        let Operation::Pattern(pattern) = &feature(name).definition.operation else {
            panic!("{name}")
        };
        let PatternSeeds::Features { features, .. } = &pattern.seeds else {
            panic!("{name} seeds")
        };
        let Picks::Named(picks) = &features.picks else {
            panic!("{name} seed picks")
        };
        assert!(
            matches!(picks.as_slice(), [pick] if matches!(&pick.target, PickTarget::FeatureResult(id) if id == &feature("Seed").id))
        );
        pattern
    };
    let parameter = |owner: &str, name: &str| {
        let id = &feature(owner).id;
        let parameter = result
            .ir()
            .design
            .parameters
            .iter()
            .find(|parameter| {
                parameter.owner
                    == Some(cadmpeg_ir::design::parameter::ParameterOwner::Feature(
                        id.clone(),
                    ))
                    && parameter
                        .name
                        .as_ref()
                        .is_some_and(|value| value.as_str() == name)
            })
            .unwrap();
        match &parameter.value {
            Some(cadmpeg_ir::design::parameter::ParameterValue::Number(value)) => value.get(),
            Some(cadmpeg_ir::design::parameter::ParameterValue::Integer(value)) => {
                f64::from(i32::try_from(*value).unwrap())
            }
            _ => panic!("{owner}.{name}"),
        }
    };
    assert_eq!(parameter("Uniform", "Length"), 12.0);
    assert_eq!(parameter("Uniform", "Occurrences"), 4.0);
    assert_eq!(parameter("TwoAxis", "Length"), 4.0);
    assert_eq!(parameter("TwoAxis", "Occurrences"), 3.0);
    assert_eq!(parameter("NativeDirection", "Length"), 8.0);
    assert_eq!(parameter("NativeDirection", "Occurrences"), 3.0);
    let PatternLayout::Linear(uniform) = &pattern("Uniform").layout else {
        panic!("uniform")
    };
    assert_eq!(
        uniform
            .first
            .direction
            .resolved
            .as_ref()
            .unwrap()
            .as_raw()
            .y,
        1.0
    );
    assert!(matches!(
        &uniform.first.run.spacing,
        Spacing::Span {
            count: Some(_),
            span: Some(_)
        }
    ));
    let PatternLayout::Linear(custom) = &pattern("Custom").layout else {
        panic!("custom")
    };
    assert_eq!(
        custom.first.direction.resolved.as_ref().unwrap().as_raw().x,
        1.0
    );
    assert!(
        matches!(&custom.first.run.spacing, Spacing::List(gaps) if matches!(gaps.as_slice(), [Some(Dimension::Literal(a)), Some(Dimension::Literal(b))] if a.get() == 2.0 && b.get() == 7.0))
    );
    let PatternLayout::Linear(grid) = &pattern("TwoAxis").layout else {
        panic!("grid")
    };
    assert!(matches!(
        &grid.first.run.spacing,
        Spacing::Span {
            count: Some(_),
            span: Some(_)
        }
    ));
    let second = grid.second.as_ref().unwrap();
    assert_eq!(second.direction.resolved.as_ref().unwrap().as_raw().y, -1.0);
    assert!(
        matches!(&second.run.spacing, Spacing::List(gaps) if matches!(gaps.as_slice(), [Some(Dimension::Literal(a)), Some(Dimension::Literal(b))] if a.get() == 1.0 && b.get() == 4.0))
    );
    let PatternLayout::Circular(polar) = &pattern("PolarCustom").layout else {
        panic!("polar")
    };
    assert!(matches!(&polar.angular.spacing, Spacing::List(gaps)
        if matches!(gaps.as_slice(), [Some(Dimension::Literal(a)), Some(Dimension::Literal(b)), Some(_)]
            if (a.get().to_degrees() - 10.0).abs() < EPS_PATTERN_ANGLE && (b.get().to_degrees() - 20.0).abs() < EPS_PATTERN_ANGLE)));
    assert!((parameter("PolarCustom", "Offset").to_degrees() - 30.0).abs() < EPS_PATTERN_ANGLE);
    let PatternLayout::Linear(native) = &pattern("NativeDirection").layout else {
        panic!("native direction")
    };
    assert!(native.first.direction.resolved.is_none());
    assert!(!native.first.direction.inputs.is_empty());
    assert!(matches!(
        &native.first.run.spacing,
        Spacing::Span {
            count: Some(_),
            span: Some(_)
        }
    ));
    assert_eq!(result.report().losses.len(), 1);
    assert_eq!(
        result.report().losses[0].code.local_code(),
        "feature.operand-not-transferred"
    );
    assert_valid_document(result.ir());
}

#[test]
fn distinguishes_absent_and_malformed_pattern_modes() {
    use cadmpeg_ir::design::feature::FeatureOperation as Operation;
    use cadmpeg_ir::design::ops::shared::{PatternLayout, Spacing};
    let pattern_document = |linear_mode: &str, polar_mode: &str, mode2: &str| {
        let linear_count = 5 + usize::from(!linear_mode.is_empty());
        let polar_count = 5 + usize::from(!polar_mode.is_empty());
        let two_axis_count = 8 + usize::from(!mode2.is_empty());
        format!(
            r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="4"><Object type="PartDesign::Feature" name="Seed" id="1"/><Object type="PartDesign::LinearPattern" name="Linear" id="2"/><Object type="PartDesign::PolarPattern" name="Polar" id="3"/><Object type="PartDesign::LinearPattern" name="TwoAxis" id="4"/></Objects>
<ObjectData Count="4">
 <Object name="Seed"><Properties Count="0"/></Object>
 <Object name="Linear"><Properties Count="{linear_count}"><Property name="Originals" type="App::PropertyLinkList"><LinkList count="1"><Link value="Seed"/></LinkList></Property><Property name="Direction" type="App::PropertyVector"><PropertyVector valueX="1" valueY="0" valueZ="0"/></Property><Property name="Length" type="App::PropertyLength"><Float value="8"/></Property><Property name="Offset" type="App::PropertyLength"><Float value="3"/></Property><Property name="Occurrences" type="App::PropertyInteger"><Integer value="3"/></Property>{linear_mode}</Properties></Object>
 <Object name="Polar"><Properties Count="{polar_count}"><Property name="Originals" type="App::PropertyLinkList"><LinkList count="1"><Link value="Seed"/></LinkList></Property><Property name="Axis" type="App::PropertyVector"><PropertyVector valueX="0" valueY="0" valueZ="1"/></Property><Property name="Angle" type="App::PropertyAngle"><Float value="180"/></Property><Property name="Offset" type="App::PropertyAngle"><Float value="45"/></Property><Property name="Occurrences" type="App::PropertyInteger"><Integer value="3"/></Property>{polar_mode}</Properties></Object>
 <Object name="TwoAxis"><Properties Count="{two_axis_count}"><Property name="Originals" type="App::PropertyLinkList"><LinkList count="1"><Link value="Seed"/></LinkList></Property><Property name="Direction" type="App::PropertyVector"><PropertyVector valueX="1" valueY="0" valueZ="0"/></Property><Property name="Mode" type="App::PropertyEnumeration"><Integer value="0"/></Property><Property name="Length" type="App::PropertyLength"><Float value="8"/></Property><Property name="Occurrences" type="App::PropertyInteger"><Integer value="3"/></Property><Property name="Direction2" type="App::PropertyVector"><PropertyVector valueX="0" valueY="1" valueZ="0"/></Property><Property name="Length2" type="App::PropertyLength"><Float value="6"/></Property><Property name="Occurrences2" type="App::PropertyIntegerConstraint"><Integer value="2"/></Property>{mode2}</Properties></Object>
</ObjectData></Document>"#
        )
    };
    let decode = |document: &str| {
        FcstdCodec
            .decode(
                &mut Cursor::new(archive(document)),
                &DecodeOptions::default(),
            )
            .expect("pattern selector document")
    };

    let absent = decode(&pattern_document("", "", ""));
    let pattern = |name: &str| {
        let feature = absent
            .ir()
            .design
            .features
            .iter()
            .find(|feature| crate::test_support::of_object(feature, name))
            .unwrap();
        let Operation::Pattern(pattern) = &feature.definition.operation else {
            panic!("{name}")
        };
        pattern
    };
    let PatternLayout::Linear(linear) = &pattern("Linear").layout else {
        panic!("linear")
    };
    assert!(matches!(
        linear.first.run.spacing,
        Spacing::Span {
            count: Some(_),
            span: Some(_)
        }
    ));
    let PatternLayout::Circular(polar) = &pattern("Polar").layout else {
        panic!("polar")
    };
    assert!(matches!(
        polar.angular.spacing,
        Spacing::Span {
            count: Some(_),
            span: Some(_)
        }
    ));
    let PatternLayout::Linear(grid) = &pattern("TwoAxis").layout else {
        panic!("grid")
    };
    assert!(matches!(
        grid.first.run.spacing,
        Spacing::Span {
            count: Some(_),
            span: Some(_)
        }
    ));
    assert!(matches!(
        grid.second.as_ref().unwrap().run.spacing,
        Spacing::Span {
            count: Some(_),
            span: Some(_)
        }
    ));
    for (owner, name, value) in [
        ("Linear", "Length", 8.0),
        ("Polar", "Angle", std::f64::consts::PI),
        ("TwoAxis", "Length", 8.0),
        ("TwoAxis", "Length2", 6.0),
    ] {
        let feature = absent
            .ir()
            .design
            .features
            .iter()
            .find(|feature| crate::test_support::of_object(feature, owner))
            .unwrap();
        let parameter = absent
            .ir()
            .design
            .parameters
            .iter()
            .find(|parameter| {
                parameter.owner
                    == Some(cadmpeg_ir::design::parameter::ParameterOwner::Feature(
                        feature.id.clone(),
                    ))
                    && parameter
                        .name
                        .as_ref()
                        .is_some_and(|name_| name_.as_str() == name)
            })
            .unwrap();
        assert!(
            matches!(&parameter.value, Some(cadmpeg_ir::design::parameter::ParameterValue::Number(actual)) if (actual.get() - value).abs() < EPS_PARAMETER_VALUE)
        );
    }
    assert!(absent.report().losses.is_empty());

    let malformed_values = [
        ("App::PropertyEnumeration", "<Integer value=\"bad\"/>"),
        ("App::PropertyString", "<String value=\"0\"/>"),
        ("App::PropertyInteger", "<Integer value=\"0\"/>"),
        (
            "App::PropertyEnumeration",
            "<Wrapper><Integer value=\"0\"/></Wrapper>",
        ),
        (
            "App::PropertyEnumeration",
            "<Integer value=\"0\"/><Integer value=\"1\"/>",
        ),
        ("App::PropertyEnumeration", "<Integer value=\"-1\"/>"),
        ("App::PropertyEnumeration", "<Integer value=\"99\"/>"),
    ];
    for target in ["Linear", "Polar", "TwoAxis"] {
        for (type_name, value) in malformed_values {
            let property_name = if target == "TwoAxis" { "Mode2" } else { "Mode" };
            let property = format!(
                r#"<Property name="{property_name}" type="{type_name}">{value}</Property>"#
            );
            let valid_mode = r#"<Property name="Mode" type="App::PropertyEnumeration"><Integer value="0"/></Property>"#;
            let valid_mode2 = r#"<Property name="Mode2" type="App::PropertyEnumeration"><Integer value="0"/></Property>"#;
            let linear_mode = if target == "Linear" {
                property.as_str()
            } else {
                valid_mode
            };
            let polar_mode = if target == "Polar" {
                property.as_str()
            } else {
                valid_mode
            };
            let mode2 = if target == "TwoAxis" {
                property.as_str()
            } else {
                valid_mode2
            };
            let result = decode(&pattern_document(linear_mode, polar_mode, mode2));
            let kind = if target == "Polar" {
                "PartDesign::PolarPattern"
            } else {
                "PartDesign::LinearPattern"
            };
            let operation = &result
                .ir()
                .design
                .features
                .iter()
                .find(|feature| crate::test_support::of_object(feature, target))
                .unwrap()
                .definition
                .operation;
            assert!(
                matches!(operation, Operation::Native { kind: actual, .. } if actual.as_str() == format!("fcstd:{kind}"))
            );
            crate::test_support::assert_native_feature_losses(
                &result,
                &[target],
                "feature.native-kind-retained",
                false,
            );
        }
    }
}

#[test]
fn distinguishes_absent_and_malformed_pattern_occurrence_and_reversal_carriers() {
    fn property_fragment(
        object: &str,
        name: &str,
        normal: &str,
        mutation: Option<(&str, &str, Option<&str>)>,
    ) -> String {
        match mutation {
            Some((target_object, target_name, replacement))
                if target_object == object && target_name == name =>
            {
                replacement.unwrap_or_default().to_owned()
            }
            _ => normal.to_owned(),
        }
    }

    fn object_fragment(name: &str, type_name: &str, properties: Vec<String>) -> String {
        let properties = properties
            .into_iter()
            .filter(|property| !property.is_empty())
            .collect::<String>();
        let count = properties.matches("<Property ").count();
        format!(
            r#"<Object name="{name}"><Properties Count="{count}">{properties}</Properties></Object>"#
        )
        .replace("><Properties", &format!(" type=\"{type_name}\"><Properties"))
    }

    fn pattern_document(mutation: Option<(&str, &str, Option<&str>)>) -> String {
        let originals = r#"<Property name="Originals" type="App::PropertyLinkList"><LinkList count="1"><Link value="Seed"/></LinkList></Property>"#;
        let direction = r#"<Property name="Direction" type="App::PropertyVector"><PropertyVector valueX="1" valueY="0" valueZ="0"/></Property>"#;
        let direction2 = r#"<Property name="Direction2" type="App::PropertyVector"><PropertyVector valueX="0" valueY="1" valueZ="0"/></Property>"#;
        let axis = r#"<Property name="Axis" type="App::PropertyVector"><PropertyVector valueX="0" valueY="0" valueZ="1"/></Property>"#;
        let mode = r#"<Property name="Mode" type="App::PropertyEnumeration"><Integer value="0"/></Property>"#;
        let mode2 = r#"<Property name="Mode2" type="App::PropertyEnumeration"><Integer value="0"/></Property>"#;
        let length =
            r#"<Property name="Length" type="App::PropertyLength"><Float value="8"/></Property>"#;
        let length2 =
            r#"<Property name="Length2" type="App::PropertyLength"><Float value="6"/></Property>"#;
        let offset =
            r#"<Property name="Offset" type="App::PropertyLength"><Float value="3"/></Property>"#;
        let offset2 =
            r#"<Property name="Offset2" type="App::PropertyLength"><Float value="2"/></Property>"#;
        let angle =
            r#"<Property name="Angle" type="App::PropertyAngle"><Float value="180"/></Property>"#;
        let angular_offset =
            r#"<Property name="Offset" type="App::PropertyAngle"><Float value="45"/></Property>"#;
        let factor =
            r#"<Property name="Factor" type="App::PropertyFloat"><Float value="1.5"/></Property>"#;

        let linear = object_fragment(
            "Linear",
            "PartDesign::LinearPattern",
            vec![
                originals.to_owned(),
                direction.to_owned(),
                mode.to_owned(),
                length.to_owned(),
                offset.to_owned(),
                property_fragment(
                    "Linear",
                    "Occurrences",
                    r#"<Property name="Occurrences" type="App::PropertyIntegerConstraint"><Integer value="4"/></Property>"#,
                    mutation,
                ),
                property_fragment(
                    "Linear",
                    "Reversed",
                    r#"<Property name="Reversed" type="App::PropertyBool"><Bool value="true"/></Property>"#,
                    mutation,
                ),
            ],
        );
        let legacy_linear = object_fragment(
            "LegacyLinear",
            "PartDesign::LinearPattern",
            vec![
                originals.to_owned(),
                direction.to_owned(),
                mode.to_owned(),
                length.to_owned(),
                r#"<Property name="Occurrences" type="App::PropertyInteger"><Integer value="4"/></Property>"#.to_owned(),
                r#"<Property name="Reversed" type="App::PropertyBool"><Bool value="false"/></Property>"#.to_owned(),
            ],
        );
        let polar = object_fragment(
            "Polar",
            "PartDesign::PolarPattern",
            vec![
                originals.to_owned(),
                axis.to_owned(),
                mode.to_owned(),
                angle.to_owned(),
                angular_offset.to_owned(),
                property_fragment(
                    "Polar",
                    "Occurrences",
                    r#"<Property name="Occurrences" type="App::PropertyIntegerConstraint"><Integer value="4"/></Property>"#,
                    mutation,
                ),
                property_fragment(
                    "Polar",
                    "Reversed",
                    r#"<Property name="Reversed" type="App::PropertyBool"><Bool value="true"/></Property>"#,
                    mutation,
                ),
            ],
        );
        let two_axis = object_fragment(
            "TwoAxis",
            "PartDesign::LinearPattern",
            vec![
                originals.to_owned(),
                direction.to_owned(),
                mode.to_owned(),
                length.to_owned(),
                r#"<Property name="Occurrences" type="App::PropertyIntegerConstraint"><Integer value="3"/></Property>"#.to_owned(),
                r#"<Property name="Reversed" type="App::PropertyBool"><Bool value="false"/></Property>"#.to_owned(),
                direction2.to_owned(),
                mode2.to_owned(),
                length2.to_owned(),
                offset2.to_owned(),
                property_fragment(
                    "TwoAxis",
                    "Occurrences2",
                    r#"<Property name="Occurrences2" type="App::PropertyIntegerConstraint"><Integer value="3"/></Property>"#,
                    mutation,
                ),
                property_fragment(
                    "TwoAxis",
                    "Reversed2",
                    r#"<Property name="Reversed2" type="App::PropertyBool"><Bool value="true"/></Property>"#,
                    mutation,
                ),
            ],
        );
        let inactive_two_axis = object_fragment(
            "InactiveTwoAxis",
            "PartDesign::LinearPattern",
            vec![
                originals.to_owned(),
                direction.to_owned(),
                mode.to_owned(),
                length.to_owned(),
                r#"<Property name="Occurrences" type="App::PropertyIntegerConstraint"><Integer value="3"/></Property>"#.to_owned(),
                r#"<Property name="Reversed" type="App::PropertyBool"><Bool value="false"/></Property>"#.to_owned(),
                direction2.to_owned(),
                mode2.to_owned(),
                length2.to_owned(),
                property_fragment(
                    "InactiveTwoAxis",
                    "Occurrences2",
                    r#"<Property name="Occurrences2" type="App::PropertyIntegerConstraint"><Integer value="1"/></Property>"#,
                    mutation,
                ),
                property_fragment(
                    "InactiveTwoAxis",
                    "Reversed2",
                    r#"<Property name="Reversed2" type="App::PropertyBool"><Bool value="false"/></Property>"#,
                    mutation,
                ),
            ],
        );
        let scaled = object_fragment(
            "Scaled",
            "PartDesign::Scaled",
            vec![
                originals.to_owned(),
                factor.to_owned(),
                property_fragment(
                    "Scaled",
                    "Occurrences",
                    r#"<Property name="Occurrences" type="App::PropertyInteger"><Integer value="4"/></Property>"#,
                    mutation,
                ),
            ],
        );

        format!(
            r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="7">
 <Object type="PartDesign::Feature" name="Seed" id="1"/>
 <Object type="PartDesign::LinearPattern" name="Linear" id="2"/>
 <Object type="PartDesign::LinearPattern" name="LegacyLinear" id="3"/>
 <Object type="PartDesign::PolarPattern" name="Polar" id="4"/>
 <Object type="PartDesign::LinearPattern" name="TwoAxis" id="5"/>
 <Object type="PartDesign::LinearPattern" name="InactiveTwoAxis" id="6"/>
 <Object type="PartDesign::Scaled" name="Scaled" id="7"/>
</Objects>
<ObjectData Count="7">
 <Object name="Seed"><Properties Count="0"/></Object>
 {linear}
 {legacy_linear}
 {polar}
 {two_axis}
 {inactive_two_axis}
 {scaled}
</ObjectData></Document>"#
        )
    }

    fn decode(document: &str) -> cadmpeg_ir::codec::DecodeResult {
        FcstdCodec
            .decode(
                &mut Cursor::new(archive(document)),
                &DecodeOptions::default(),
            )
            .expect("pattern carrier document")
    }

    fn assert_native(result: &cadmpeg_ir::codec::DecodeResult, name: &str, kind: &str) {
        let feature = result
            .ir()
            .design
            .features
            .iter()
            .find(|feature| crate::test_support::of_object(feature, name))
            .unwrap();
        assert!(
            matches!(&feature.definition.operation, cadmpeg_ir::design::feature::FeatureOperation::Native { kind: actual, .. } if actual.as_str() == format!("fcstd:{kind}"))
        );
        crate::test_support::assert_native_feature_losses(
            result,
            &[name],
            "feature.native-kind-retained",
            false,
        );
    }
    fn pattern<'a>(
        result: &'a cadmpeg_ir::codec::DecodeResult,
        name: &str,
    ) -> &'a cadmpeg_ir::design::ops::body::Pattern {
        let feature = result
            .ir()
            .design
            .features
            .iter()
            .find(|feature| crate::test_support::of_object(feature, name))
            .unwrap();
        let cadmpeg_ir::design::feature::FeatureOperation::Pattern(pattern) =
            &feature.definition.operation
        else {
            panic!("{name}")
        };
        pattern
    }
    fn count(
        result: &cadmpeg_ir::codec::DecodeResult,
        value: &cadmpeg_ir::design::dimension::Dimension<u32>,
    ) -> u32 {
        use cadmpeg_ir::design::{dimension::Dimension, parameter::ParameterValue};
        match value {
            Dimension::Literal(value) => *value,
            Dimension::Parameter(id) => {
                let parameter = result
                    .ir()
                    .design
                    .parameters
                    .iter()
                    .find(|parameter| &parameter.id == id)
                    .unwrap();
                let Some(ParameterValue::Integer(value)) = &parameter.value else {
                    panic!("count parameter")
                };
                u32::try_from(*value).unwrap()
            }
            Dimension::Negated(_) => panic!("negative count"),
        }
    }
    fn run_count(
        result: &cadmpeg_ir::codec::DecodeResult,
        spacing: &cadmpeg_ir::design::ops::shared::Spacing<cadmpeg_ir::scalar::Length>,
    ) -> u32 {
        use cadmpeg_ir::design::ops::shared::Spacing;
        match spacing {
            Spacing::Span {
                count: Some(value), ..
            }
            | Spacing::Pitch {
                count: Some(value), ..
            } => count(result, value),
            _ => panic!("spacing count"),
        }
    }
    use cadmpeg_ir::design::ops::shared::PatternLayout;
    let selected = decode(&pattern_document(None));
    for (name, expected, direction) in [
        ("Linear", 4, -1.0),
        ("LegacyLinear", 4, 1.0),
        ("InactiveTwoAxis", 3, 1.0),
    ] {
        let PatternLayout::Linear(layout) = &pattern(&selected, name).layout else {
            panic!("{name}")
        };
        assert_eq!(run_count(&selected, &layout.first.run.spacing), expected);
        assert_eq!(
            layout.first.direction.resolved.as_ref().unwrap().as_raw().x,
            direction
        );
        assert!(layout.second.is_none());
    }
    let PatternLayout::Circular(polar) = &pattern(&selected, "Polar").layout else {
        panic!("polar")
    };
    assert_eq!(
        polar.axis.resolved.as_ref().unwrap().direction.as_raw().z,
        -1.0
    );
    let cadmpeg_ir::design::ops::shared::Spacing::Span {
        count: Some(occurrences),
        span: Some(angle),
    } = &polar.angular.spacing
    else {
        panic!("polar spacing")
    };
    assert_eq!(count(&selected, occurrences), 4);
    let cadmpeg_ir::design::dimension::Dimension::Parameter(angle_id) = angle else {
        panic!("polar angle parameter")
    };
    let value = &selected
        .ir()
        .design
        .parameters
        .iter()
        .find(|parameter| &parameter.id == angle_id)
        .unwrap()
        .value;
    assert!(
        matches!(value, Some(cadmpeg_ir::design::parameter::ParameterValue::Number(angle)) if (angle.get() - std::f64::consts::PI).abs() < EPS_PATTERN_ANGLE)
    );
    let PatternLayout::Linear(grid) = &pattern(&selected, "TwoAxis").layout else {
        panic!("grid")
    };
    assert_eq!(run_count(&selected, &grid.first.run.spacing), 3);
    let second = grid.second.as_ref().unwrap();
    assert_eq!(run_count(&selected, &second.run.spacing), 3);
    assert_eq!(second.direction.resolved.as_ref().unwrap().as_raw().y, -1.0);
    let PatternLayout::Scale(scale) = &pattern(&selected, "Scaled").layout else {
        panic!("scale")
    };
    assert_eq!(count(&selected, scale.count.as_ref().unwrap()), 4);
    assert!(selected.report().losses.is_empty());
    for (object, name) in [
        ("Linear", "Reversed"),
        ("Linear", "Occurrences"),
        ("Polar", "Reversed"),
        ("Polar", "Occurrences"),
        ("TwoAxis", "Reversed2"),
        ("TwoAxis", "Occurrences2"),
        ("Scaled", "Occurrences"),
    ] {
        let result = decode(&pattern_document(Some((object, name, None))));
        assert!(result.report().losses.is_empty(), "{object}.{name}");
        match (object, name, &pattern(&result, object).layout) {
            ("Linear", "Reversed", PatternLayout::Linear(layout)) => assert_eq!(
                layout.first.direction.resolved.as_ref().unwrap().as_raw().x,
                1.0
            ),
            ("Linear", "Occurrences", PatternLayout::Linear(layout)) => {
                assert_eq!(run_count(&result, &layout.first.run.spacing), 2);
            }
            ("Polar", "Reversed", PatternLayout::Circular(layout)) => assert_eq!(
                layout.axis.resolved.as_ref().unwrap().direction.as_raw().z,
                1.0
            ),
            ("Polar", "Occurrences", PatternLayout::Circular(layout)) => {
                use cadmpeg_ir::design::ops::shared::Spacing;
                let Spacing::Span {
                    count: Some(value), ..
                } = &layout.angular.spacing
                else {
                    panic!("polar count")
                };
                assert_eq!(count(&result, value), 3);
                assert_eq!(
                    layout.axis.resolved.as_ref().unwrap().direction.as_raw().z,
                    -1.0
                );
            }
            ("TwoAxis", "Reversed2", PatternLayout::Linear(layout)) => assert_eq!(
                layout
                    .second
                    .as_ref()
                    .unwrap()
                    .direction
                    .resolved
                    .as_ref()
                    .unwrap()
                    .as_raw()
                    .y,
                1.0
            ),
            ("TwoAxis", "Occurrences2", PatternLayout::Linear(layout)) => {
                assert!(layout.second.is_none());
                assert_eq!(run_count(&result, &layout.first.run.spacing), 3);
            }
            ("Scaled", "Occurrences", PatternLayout::Scale(layout)) => {
                assert_eq!(count(&result, layout.count.as_ref().unwrap()), 2);
            }
            _ => panic!("{object}.{name}"),
        }
    }
    let inactive_reversal = decode(&pattern_document(Some((
        "InactiveTwoAxis",
        "Reversed2",
        Some(
            r#"<Property name="Reversed2" type="App::PropertyString"><String value="true"/></Property>"#,
        ),
    ))));
    let PatternLayout::Linear(layout) = &pattern(&inactive_reversal, "InactiveTwoAxis").layout
    else {
        panic!("inactive")
    };
    assert!(layout.second.is_none());
    assert_eq!(run_count(&inactive_reversal, &layout.first.run.spacing), 3);
    assert!(inactive_reversal.report().losses.is_empty());

    let boolean_variants = [
        ("App::PropertyString", r#"<String value="true"/>"#),
        ("App::PropertyInteger", r#"<Integer value="1"/>"#),
        ("App::PropertyBool", r#"<Bool value="1"/>"#),
        (
            "App::PropertyBool",
            r#"<Wrapper><Bool value="true"/></Wrapper>"#,
        ),
        (
            "App::PropertyBool",
            r#"<Bool value="true"/><Bool value="false"/>"#,
        ),
    ];
    for (object, name) in [
        ("Linear", "Reversed"),
        ("Polar", "Reversed"),
        ("TwoAxis", "Reversed2"),
    ] {
        for (type_name, value) in boolean_variants {
            let replacement =
                format!(r#"<Property name="{name}" type="{type_name}">{value}</Property>"#);
            let result = decode(&pattern_document(Some((
                object,
                name,
                Some(replacement.as_str()),
            ))));
            assert_native(
                &result,
                object,
                if object == "Polar" {
                    "PartDesign::PolarPattern"
                } else {
                    "PartDesign::LinearPattern"
                },
            );
        }
    }

    let constrained_variants = [
        ("App::PropertyFloat", r#"<Float value="4"/>"#),
        ("App::PropertyEnumeration", r#"<Integer value="4"/>"#),
        (
            "App::PropertyIntegerConstraint",
            r#"<Integer value="bad"/>"#,
        ),
        (
            "App::PropertyIntegerConstraint",
            r#"<Wrapper><Integer value="4"/></Wrapper>"#,
        ),
        (
            "App::PropertyIntegerConstraint",
            r#"<Integer value="4"/><Integer value="4"/>"#,
        ),
        ("App::PropertyIntegerConstraint", r#"<Integer value="-1"/>"#),
        ("App::PropertyIntegerConstraint", r#"<Integer value="0"/>"#),
    ];
    for object in ["Linear", "Polar"] {
        for (type_name, value) in constrained_variants {
            let replacement =
                format!(r#"<Property name="Occurrences" type="{type_name}">{value}</Property>"#);
            let result = decode(&pattern_document(Some((
                object,
                "Occurrences",
                Some(replacement.as_str()),
            ))));
            assert_native(
                &result,
                object,
                if object == "Polar" {
                    "PartDesign::PolarPattern"
                } else {
                    "PartDesign::LinearPattern"
                },
            );
        }
    }

    let second_occurrence_variants = [
        ("App::PropertyInteger", r#"<Integer value="3"/>"#),
        ("App::PropertyFloat", r#"<Float value="3"/>"#),
        (
            "App::PropertyIntegerConstraint",
            r#"<Integer value="bad"/>"#,
        ),
        (
            "App::PropertyIntegerConstraint",
            r#"<Wrapper><Integer value="3"/></Wrapper>"#,
        ),
        (
            "App::PropertyIntegerConstraint",
            r#"<Integer value="3"/><Integer value="3"/>"#,
        ),
        ("App::PropertyIntegerConstraint", r#"<Integer value="-1"/>"#),
        ("App::PropertyIntegerConstraint", r#"<Integer value="0"/>"#),
    ];
    for (type_name, value) in second_occurrence_variants {
        let replacement =
            format!(r#"<Property name="Occurrences2" type="{type_name}">{value}</Property>"#);
        let result = decode(&pattern_document(Some((
            "TwoAxis",
            "Occurrences2",
            Some(replacement.as_str()),
        ))));
        assert_native(&result, "TwoAxis", "PartDesign::LinearPattern");
    }

    let scaled_occurrence_variants = [
        ("App::PropertyIntegerConstraint", r#"<Integer value="4"/>"#),
        ("App::PropertyFloat", r#"<Float value="4"/>"#),
        ("App::PropertyInteger", r#"<Integer value="bad"/>"#),
        (
            "App::PropertyInteger",
            r#"<Wrapper><Integer value="4"/></Wrapper>"#,
        ),
        (
            "App::PropertyInteger",
            r#"<Integer value="4"/><Integer value="4"/>"#,
        ),
        ("App::PropertyInteger", r#"<Integer value="-1"/>"#),
        ("App::PropertyInteger", r#"<Integer value="0"/>"#),
    ];
    for (type_name, value) in scaled_occurrence_variants {
        let replacement =
            format!(r#"<Property name="Occurrences" type="{type_name}">{value}</Property>"#);
        let result = decode(&pattern_document(Some((
            "Scaled",
            "Occurrences",
            Some(replacement.as_str()),
        ))));
        assert_native(&result, "Scaled", "PartDesign::Scaled");
    }
}

#[test]
fn resolves_datum_references_for_polar_and_mirror_patterns() {
    use cadmpeg_ir::design::feature::FeatureOperation as Operation;
    use cadmpeg_ir::design::ops::shared::PatternLayout;
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="7">
 <Object type="Part::Box" name="Seed" id="1"/>
 <Object type="App::Line" name="Axis" id="2"/>
 <Object type="App::Plane" name="Plane" id="3"/>
 <Object type="PartDesign::PolarPattern" name="Ring" id="4"/>
 <Object type="PartDesign::Mirrored" name="Mirror" id="5"/>
 <Object type="PartDesign::Body" name="Body" id="6"/>
 <Object type="PartDesign::Mirrored" name="FaceMirror" id="7"/>
</Objects>
<ObjectData Count="7">
 <Object name="Seed"><Properties Count="3"><Property name="Length" type="App::PropertyLength"><Float value="1"/></Property><Property name="Width" type="App::PropertyLength"><Float value="1"/></Property><Property name="Height" type="App::PropertyLength"><Float value="1"/></Property></Properties></Object>
 <Object name="Axis"><Properties Count="1"><Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="1" Py="2" Pz="3" Q0="0" Q1="0" Q2="0" Q3="1"/></Property></Properties></Object>
 <Object name="Plane"><Properties Count="1"><Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="4" Py="5" Pz="6" Q0="0" Q1="0" Q2="0" Q3="1"/></Property></Properties></Object>
 <Object name="Ring"><Properties Count="5">
  <Property name="Originals" type="App::PropertyLinkList"><LinkList count="1"><Link value="Seed"/></LinkList></Property>
  <Property name="Axis" type="App::PropertyLinkSub"><LinkSub value="Axis" count="1"><Sub value=""/></LinkSub></Property>
  <Property name="Mode" type="App::PropertyEnumeration"><Integer value="0"/></Property>
  <Property name="Angle" type="App::PropertyAngle"><Float value="360"/></Property>
  <Property name="Occurrences" type="App::PropertyInteger"><Integer value="4"/></Property>
 </Properties></Object>
 <Object name="Mirror"><Properties Count="2">
  <Property name="Originals" type="App::PropertyLinkList"><LinkList count="0"/></Property>
  <Property name="MirrorPlane" type="App::PropertyLinkSub"><LinkSub value="Plane" count="1"><Sub value=""/></LinkSub></Property>
 </Properties></Object>
 <Object name="FaceMirror"><Properties Count="2">
  <Property name="Originals" type="App::PropertyLinkList"><LinkList count="2"><Link value="Seed"/><Link value="Plane"/></LinkList></Property>
  <Property name="MirrorPlane" type="App::PropertyLinkSub"><LinkSub value="Seed" count="1"><Sub value="Face1"/></LinkSub></Property>
 </Properties></Object>
 <Object name="Body"><Properties Count="1">
  <Property name="Group" type="App::PropertyLinkList"><LinkList count="3"><Link value="Seed"/><Link value="Mirror"/><Link value="FaceMirror"/></LinkList></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("referenced patterns");
    let pattern = |name: &str| {
        let feature = result
            .ir()
            .design
            .features
            .iter()
            .find(|feature| crate::test_support::of_object(feature, name))
            .unwrap();
        let Operation::Pattern(pattern) = &feature.definition.operation else {
            panic!("{name}")
        };
        pattern
    };
    let PatternLayout::Circular(ring) = &pattern("Ring").layout else {
        panic!("ring")
    };
    let axis = ring.axis.resolved.as_ref().unwrap();
    assert_eq!(
        axis.origin.get(),
        cadmpeg_ir::math::Point3::new(1.0, 2.0, 3.0)
    );
    assert_eq!(
        *axis.direction.as_raw(),
        cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0)
    );
    assert!(!ring.axis.inputs.is_empty());
    let PatternLayout::Mirror(mirror) = &pattern("Mirror").layout else {
        panic!("mirror")
    };
    let plane = mirror.plane.resolved.as_ref().unwrap();
    assert_eq!(
        plane.origin.get(),
        cadmpeg_ir::math::Point3::new(4.0, 5.0, 6.0)
    );
    assert_eq!(
        *plane.normal.as_raw(),
        cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0)
    );
    let PatternLayout::Mirror(face) = &pattern("FaceMirror").layout else {
        panic!("face mirror")
    };
    assert!(face.plane.resolved.is_none());
    assert!(!face.plane.inputs.is_empty());
    let properties = result
        .ir()
        .native
        .namespace_any("fcstd")
        .unwrap()
        .arena_as::<crate::native::PropertyRecord>("properties")
        .unwrap();
    assert!(properties
        .iter()
        .any(|property| property.owner.ends_with("#FaceMirror")
            && property.name == "MirrorPlane"
            && property
                .links()
                .iter()
                .flatten()
                .any(|link| link.subelements() == ["Face1"])));
    assert!(non_placement_losses(result.report()).is_empty());
}

#[test]
fn rejects_ambiguous_axis_and_plane_reference_carriers() {
    use cadmpeg_ir::design::feature::FeatureOperation as Operation;
    use cadmpeg_ir::design::ops::shared::PatternLayout;
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="8">
 <Object type="Part::Box" name="Seed" id="1"/>
 <Object type="PartDesign::Line" name="AxisLine" id="2"/>
 <Object type="PartDesign::CoordinateSystem" name="AxisSystem" id="3"/>
 <Object type="PartDesign::Plane" name="PlaneA" id="4"/>
 <Object type="PartDesign::Plane" name="PlaneB" id="5"/>
 <Object type="PartDesign::PolarPattern" name="MultipleTargets" id="6"/>
 <Object type="PartDesign::PolarPattern" name="MultipleSelectors" id="7"/>
 <Object type="PartDesign::Mirrored" name="MultiplePlanes" id="8"/>
</Objects>
<ObjectData Count="8">
 <Object name="Seed"><Properties Count="3"><Property name="Length" type="App::PropertyLength"><Float value="1"/></Property><Property name="Width" type="App::PropertyLength"><Float value="1"/></Property><Property name="Height" type="App::PropertyLength"><Float value="1"/></Property></Properties></Object>
 <Object name="AxisLine"><Properties Count="1"><Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property></Properties></Object>
 <Object name="AxisSystem"><Properties Count="1"><Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property></Properties></Object>
 <Object name="PlaneA"><Properties Count="1"><Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property></Properties></Object>
 <Object name="PlaneB"><Properties Count="1"><Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property></Properties></Object>
 <Object name="MultipleTargets"><Properties Count="4">
  <Property name="Originals" type="App::PropertyLinkList"><LinkList count="1"><Link value="Seed"/></LinkList></Property>
  <Property name="Axis" type="App::PropertyLinkSubList"><LinkSubList count="2"><Link obj="AxisLine" sub=""/><Link obj="AxisSystem" sub=""/></LinkSubList></Property>
  <Property name="Angle" type="App::PropertyAngle"><Float value="90"/></Property>
  <Property name="Occurrences" type="App::PropertyInteger"><Integer value="3"/></Property>
 </Properties></Object>
 <Object name="MultipleSelectors"><Properties Count="4">
  <Property name="Originals" type="App::PropertyLinkList"><LinkList count="1"><Link value="Seed"/></LinkList></Property>
  <Property name="Axis" type="App::PropertyLinkSub"><LinkSub value="AxisSystem" count="2"><Sub value="Z_Axis"/><Sub value="X_Axis"/></LinkSub></Property>
  <Property name="Angle" type="App::PropertyAngle"><Float value="90"/></Property>
  <Property name="Occurrences" type="App::PropertyInteger"><Integer value="3"/></Property>
 </Properties></Object>
 <Object name="MultiplePlanes"><Properties Count="2">
  <Property name="Originals" type="App::PropertyLinkList"><LinkList count="1"><Link value="Seed"/></LinkList></Property>
  <Property name="MirrorPlane" type="App::PropertyLinkSubList"><LinkSubList count="2"><Link obj="PlaneA" sub=""/><Link obj="PlaneB" sub=""/></LinkSubList></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("ambiguous datum references");
    let feature = |name: &str| {
        result
            .ir()
            .design
            .features
            .iter()
            .find(|feature| crate::test_support::of_object(feature, name))
            .unwrap()
    };
    for name in ["MultipleTargets", "MultipleSelectors"] {
        assert!(
            matches!(&feature(name).definition.operation, Operation::Native { kind, .. } if kind.as_str() == "fcstd:PartDesign::PolarPattern")
        );
    }
    let Operation::Pattern(pattern) = &feature("MultiplePlanes").definition.operation else {
        panic!("mirror")
    };
    let PatternLayout::Mirror(mirror) = &pattern.layout else {
        panic!("mirror layout")
    };
    assert!(mirror.plane.resolved.is_none());
    assert!(!mirror.plane.inputs.is_empty());
    let properties = result
        .ir()
        .native
        .namespace_any("fcstd")
        .unwrap()
        .arena_as::<crate::native::PropertyRecord>("properties")
        .unwrap();
    assert!(properties
        .iter()
        .any(|property| property.owner.ends_with("#MultiplePlanes")
            && property.name == "MirrorPlane"
            && property.links().len() == 2));
    assert_eq!(non_placement_losses(result.report()).len(), 2);
    assert!(non_placement_losses(result.report()).iter().all(|loss| {
        loss.code.namespace() == "fcstd"
            && loss.code.local_code() == "feature.native-kind-retained"
            && loss.severity == cadmpeg_ir::report::Severity::Blocking
    }));
}

#[test]
fn transfers_progressive_scale_and_ordered_multi_transform_stages() {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::feature::FeatureOperation as Operation;
    use cadmpeg_ir::design::ops::shared::{CompositeStage, PatternLayout, Spacing};
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="4">
 <Object type="Part::Box" name="Seed" id="1"/>
 <Object type="PartDesign::LinearPattern" name="Linear" id="2"/>
 <Object type="PartDesign::Scaled" name="Scaled" id="3"/>
 <Object type="PartDesign::MultiTransform" name="Multi" id="4"/>
</Objects>
<ObjectData Count="4">
 <Object name="Seed"><Properties Count="3"><Property name="Length" type="App::PropertyLength"><Float value="1"/></Property><Property name="Width" type="App::PropertyLength"><Float value="1"/></Property><Property name="Height" type="App::PropertyLength"><Float value="1"/></Property></Properties></Object>
 <Object name="Linear"><Properties Count="6">
  <Property name="Originals" type="App::PropertyLinkList"><LinkList count="0"/></Property>
  <Property name="Direction" type="App::PropertyVector"><PropertyVector valueX="1" valueY="0" valueZ="0"/></Property>
  <Property name="Mode" type="App::PropertyEnumeration"><Integer value="0"/></Property>
  <Property name="Length" type="App::PropertyLength"><Float value="8"/></Property>
  <Property name="ExpressionEngine" type="App::PropertyExpressionEngine"><ExpressionEngine count="1"><Expression path=".Length" expression="4 mm * 2"/></ExpressionEngine></Property>
  <Property name="Occurrences" type="App::PropertyInteger"><Integer value="3"/></Property>
 </Properties></Object>
 <Object name="Scaled"><Properties Count="3">
  <Property name="Originals" type="App::PropertyLinkList"><LinkList count="0"/></Property>
  <Property name="Factor" type="App::PropertyFloat"><Float value="2.5"/></Property>
  <Property name="Occurrences" type="App::PropertyInteger"><Integer value="3"/></Property>
 </Properties></Object>
 <Object name="Multi"><Properties Count="2">
  <Property name="Originals" type="App::PropertyLinkList"><LinkList count="1"><Link value="Seed"/></LinkList></Property>
  <Property name="Transformations" type="App::PropertyLinkList"><LinkList count="2"><Link value="Linear"/><Link value="Scaled"/></LinkList></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("scaled multi-transform");
    let pattern = |name: &str| {
        let feature = result
            .ir()
            .design
            .features
            .iter()
            .find(|feature| crate::test_support::of_object(feature, name))
            .unwrap();
        let Operation::Pattern(pattern) = &feature.definition.operation else {
            panic!("{name}")
        };
        pattern
    };
    let properties = result
        .ir()
        .native
        .namespace_any("fcstd")
        .unwrap()
        .arena_as::<crate::native::PropertyRecord>("properties")
        .unwrap();
    let transformations = properties
        .iter()
        .find(|property| property.owner.ends_with("#Multi") && property.name == "Transformations")
        .unwrap();
    assert_eq!(
        transformations
            .links()
            .iter()
            .flatten()
            .filter_map(|link| link.object())
            .collect::<Vec<_>>(),
        ["fcstd:native:object#Linear", "fcstd:native:object#Scaled"]
    );
    assert!(properties
        .iter()
        .any(|property| property.owner.ends_with("#Scaled")
            && property.name == "Factor"
            && property.xml.text().contains("2.5")));
    let PatternLayout::Composite(stages) = &pattern("Multi").layout else {
        panic!("composite")
    };
    let [CompositeStage::Linear(linear), CompositeStage::Scale(scale)] = stages.as_slice() else {
        panic!("ordered stages")
    };
    assert!(matches!(
        &linear.first.run.spacing,
        Spacing::Span {
            count: Some(Dimension::Literal(3)),
            ..
        }
    ));
    assert!(matches!(&scale.count, Some(Dimension::Literal(3))));
    assert!(matches!(&scale.factor, Some(Dimension::Literal(value)) if value.get() == 2.5));
    let losses = non_placement_losses(result.report());
    assert!(losses
        .iter()
        .any(|loss| { loss.code.local_code() == "feature.operand-not-transferred" }));
    let stage_loss = crate::loss::FreecadLossCode::ParameterStageNotTransferred
        .note("")
        .code;
    for parameter in [
        "Linear:Length",
        "Linear:Occurrences",
        "Scaled:Factor",
        "Scaled:Occurrences",
    ] {
        assert!(
            losses
                .iter()
                .any(|loss| { loss.code == stage_loss && loss.message.contains(parameter) }),
            "missing loss for {parameter}: {losses:?}"
        );
    }
}

const EPS_ORIGIN_AXIS: f64 = 1.0e-12;

/// An `App::Line` lies along its placement's local X axis. The Origin's
/// X, Y, and Z axis lines carry the identity and the two 120-degree rotations
/// that carry X onto Y and Z.
#[test]
fn polar_pattern_about_origin_axis_lines_uses_local_x_of_the_line() {
    let h = 0.5;
    let axes = [
        ("X_Axis", [0.0, 0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
        ("Y_Axis", [h, h, h, h], [0.0, 1.0, 0.0]),
        ("Z_Axis", [h, -h, h, h], [0.0, 0.0, 1.0]),
    ];
    for (name, q, expected) in axes {
        let document = format!(
            r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="4">
 <Object type="Part::Box" name="Seed" id="1"/>
 <Object type="App::Line" name="{name}" id="2"/>
 <Object type="PartDesign::PolarPattern" name="Ring" id="3"/>
 <Object type="PartDesign::Body" name="Body" id="4"/>
</Objects>
<ObjectData Count="4">
 <Object name="Seed"><Properties Count="3"><Property name="Length" type="App::PropertyLength"><Float value="1"/></Property><Property name="Width" type="App::PropertyLength"><Float value="1"/></Property><Property name="Height" type="App::PropertyLength"><Float value="1"/></Property></Properties></Object>
 <Object name="{name}"><Properties Count="1"><Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="0" Q0="{q0}" Q1="{q1}" Q2="{q2}" Q3="{q3}"/></Property></Properties></Object>
 <Object name="Ring"><Properties Count="5">
  <Property name="Originals" type="App::PropertyLinkList"><LinkList count="1"><Link value="Seed"/></LinkList></Property>
  <Property name="Axis" type="App::PropertyLinkSub"><LinkSub value="{name}" count="1"><Sub value=""/></LinkSub></Property>
  <Property name="Mode" type="App::PropertyEnumeration"><Integer value="0"/></Property>
  <Property name="Angle" type="App::PropertyAngle"><Float value="360"/></Property>
  <Property name="Occurrences" type="App::PropertyInteger"><Integer value="6"/></Property>
 </Properties></Object>
 <Object name="Body"><Properties Count="1">
  <Property name="Group" type="App::PropertyLinkList"><LinkList count="2"><Link value="Seed"/><Link value="Ring"/></LinkList></Property>
 </Properties></Object>
</ObjectData></Document>"#,
            q0 = q[0],
            q1 = q[1],
            q2 = q[2],
            q3 = q[3],
        );
        let result = FcstdCodec
            .decode(
                &mut Cursor::new(archive(&document)),
                &DecodeOptions::default(),
            )
            .expect("origin axis pattern");
        let ring = result
            .ir()
            .design
            .features
            .iter()
            .find(|feature| crate::test_support::of_object(feature, "Ring"))
            .expect("pattern");
        let cadmpeg_ir::design::feature::FeatureOperation::Pattern(pattern) =
            &ring.definition.operation
        else {
            panic!("{name}: pattern")
        };
        let cadmpeg_ir::design::ops::shared::PatternLayout::Circular(layout) = &pattern.layout
        else {
            panic!("{name}: circular")
        };
        let axis_dir = layout.axis.resolved.as_ref().unwrap().direction.as_raw();
        let cadmpeg_ir::design::ops::shared::Spacing::Fit {
            count: Some(cadmpeg_ir::design::dimension::Dimension::Parameter(id)),
        } = &layout.angular.spacing
        else {
            panic!("{name}: spacing")
        };
        let parameter = result
            .ir()
            .design
            .parameters
            .iter()
            .find(|parameter| &parameter.id == id)
            .unwrap();
        assert!(matches!(
            parameter.value,
            Some(cadmpeg_ir::design::parameter::ParameterValue::Integer(6))
        ));
        assert!(
            (axis_dir.x - expected[0]).abs() < EPS_ORIGIN_AXIS
                && (axis_dir.y - expected[1]).abs() < EPS_ORIGIN_AXIS
                && (axis_dir.z - expected[2]).abs() < EPS_ORIGIN_AXIS,
            "{name}: {axis_dir:?}"
        );
    }
}

/// Each form of direction reference resolves to the axis the file states, or
/// the report names the direction. The cases without an axis name a line of a
/// sketch with no geometry or an edge of an object with no shape. Two bodies hold their own origin lines under
/// numbered names.
#[test]
fn direction_references_resolve_the_stated_axis_or_are_reported() {
    use cadmpeg_ir::design::feature::FeatureOperation as Operation;
    use cadmpeg_ir::design::ops::shared::PatternLayout;
    let h = 0.5;
    let q = std::f64::consts::FRAC_1_SQRT_2;
    let cases: [(&str, &str, Option<[f64; 3]>); 9] = [
        ("Y_Axis001", "", Some([0.0, 1.0, 0.0])),
        ("Z_Axis012", "", Some([0.0, 0.0, 1.0])),
        ("Sketch", "H_Axis", Some([1.0, 0.0, 0.0])),
        ("Sketch", "V_Axis", Some([0.0, 0.0, 1.0])),
        ("Sketch", "N_Axis", Some([0.0, -1.0, 0.0])),
        ("Sketch", "Axis0", None),
        ("Sketch", "Edge1", None),
        ("Datum", "", Some([0.0, 0.0, 1.0])),
        ("Seed", "Edge1", None),
    ];
    let placed = |name: &str, [x, y, z, w]: [f64; 4]| {
        format!(
            r#"<Object name="{name}"><Properties Count="1"><Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="0" Q0="{x}" Q1="{y}" Q2="{z}" Q3="{w}"/></Property></Properties></Object>"#
        )
    };
    for (target, sub, expected) in cases {
        let document = format!(
            r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="10">
 <Object type="Part::Box" name="Seed" id="1"/>
 <Object type="App::Line" name="Y_Axis001" id="2"/>
 <Object type="App::Line" name="Z_Axis012" id="3"/>
 <Object type="Sketcher::SketchObject" name="Sketch" id="4"/>
 <Object type="PartDesign::Line" name="Datum" id="5"/>
 <Object type="PartDesign::LinearPattern" name="Run" id="6"/>
 <Object type="PartDesign::Body" name="Body" id="7"/>
 <Object type="App::Origin" name="Origin001" id="8"/>
 <Object type="App::Origin" name="Origin012" id="9"/>
 <Object type="PartDesign::Mirrored" name="Mirror" id="10"/>
</Objects>
<ObjectData Count="10">
 <Object name="Seed"><Properties Count="3"><Property name="Length" type="App::PropertyLength"><Float value="1"/></Property><Property name="Width" type="App::PropertyLength"><Float value="1"/></Property><Property name="Height" type="App::PropertyLength"><Float value="1"/></Property></Properties></Object>
 {y_axis}
 {z_axis}
 {sketch}
 {datum}
 <Object name="Run"><Properties Count="4">
  <Property name="Originals" type="App::PropertyLinkList"><LinkList count="1"><Link value="Seed"/></LinkList></Property>
  <Property name="Direction" type="App::PropertyLinkSub"><LinkSub value="{target}" count="1"><Sub value="{sub}"/></LinkSub></Property>
  <Property name="Length" type="App::PropertyLength"><Float value="8"/></Property>
  <Property name="Occurrences" type="App::PropertyInteger"><Integer value="3"/></Property>
 </Properties></Object>
 <Object name="Body"><Properties Count="1">
  <Property name="Group" type="App::PropertyLinkList"><LinkList count="3"><Link value="Sketch"/><Link value="Seed"/><Link value="Run"/></LinkList></Property>
 </Properties></Object>
 <Object name="Origin001"><Properties Count="0"/></Object>
 <Object name="Origin012"><Properties Count="0"/></Object>
 <Object name="Mirror"><Properties Count="2">
  <Property name="Originals" type="App::PropertyLinkList"><LinkList count="1"><Link value="Seed"/></LinkList></Property>
  <Property name="MirrorPlane" type="App::PropertyLinkSub"><LinkSub value="Sketch" count="1"><Sub value="H_Axis"/></LinkSub></Property>
 </Properties></Object>
</ObjectData></Document>"#,
            y_axis = placed("Y_Axis001", [h, h, h, h]),
            z_axis = placed("Z_Axis012", [h, -h, h, h]),
            sketch = placed("Sketch", [q, 0.0, 0.0, q]),
            datum = placed("Datum", [0.0, 0.0, 0.0, 1.0]),
        );
        let result = FcstdCodec
            .decode(
                &mut Cursor::new(archive(&document)),
                &DecodeOptions::default(),
            )
            .expect("referenced direction");
        let run = result
            .ir()
            .design
            .features
            .iter()
            .find(|feature| crate::test_support::of_object(feature, "Run"))
            .expect("pattern");
        let Operation::Pattern(pattern) = &run.definition.operation else {
            panic!("{target}.{sub}: pattern")
        };
        let PatternLayout::Linear(layout) = &pattern.layout else {
            panic!("{target}.{sub}: linear")
        };
        let resolved = layout.first.direction.resolved.as_ref().map(|direction| {
            let direction = direction.as_raw();
            [direction.x, direction.y, direction.z]
        });
        let reported = result.report().losses.iter().any(|loss| {
            loss.code.local_code() == "feature.operand-not-transferred"
                && loss.message.contains("pattern direction")
        });
        assert_eq!(resolved.is_none(), reported, "{target}.{sub}");
        if let Some(expected) = expected {
            let resolved = resolved.expect("a resolved direction");
            assert!(
                resolved
                    .iter()
                    .zip(expected)
                    .all(|(read, stated)| (read - stated).abs() < EPS_ORIGIN_AXIS),
                "{target}.{sub}: {resolved:?}"
            );
        }

        // The plane through a sketch's H axis is normal to its V axis.
        let mirror = result
            .ir()
            .design
            .features
            .iter()
            .find(|feature| crate::test_support::of_object(feature, "Mirror"))
            .expect("mirror");
        let Operation::Pattern(mirror) = &mirror.definition.operation else {
            panic!("mirror")
        };
        let PatternLayout::Mirror(mirror) = &mirror.layout else {
            panic!("mirror layout")
        };
        let normal = *mirror.plane.resolved.as_ref().unwrap().normal.as_raw();
        assert!((normal.z - 1.0).abs() < EPS_ORIGIN_AXIS, "{normal:?}");
    }
}
