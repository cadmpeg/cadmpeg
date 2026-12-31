// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::decode::DecodeDepth;
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::design::feature::FeatureOperation;

use super::{cadir_round_trip, decode, CORE_OPERATIONS, DESIGN_HISTORY};
use crate::test_support::test_archive::{archive, archive_entries};

const EPS_LENGTH: f64 = 1.0e-9;
const EPS_AXIS_COMPONENT: f64 = 1.0e-9;
const EPS_ANGLE_LOOSE: f64 = 1.0e-9;
const EPS_ANGLE: f64 = 1.0e-12;

#[test]
fn native_features_keep_their_values_and_charge_an_unheld_support() {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::feature::StoredOrigin;
    use cadmpeg_ir::design::names::CodecName;
    use cadmpeg_ir::design::options::{BlankText, NativeOption};
    use cadmpeg_ir::{Codec, DecodeOptions};
    use std::io::Cursor;

    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="4"><Object type="PartDesign::FeatureBase" name="Base"/><Object type="PartDesign::SubShapeBinder" name="Bind"/><Object type="PartDesign::SubShapeBinder" name="External"/><Object type="Part::ImportStep" name="Import"/></Objects>
<ObjectData Count="4">
<Object name="Base"><Properties Count="10"><Property name="Axis" type="App::PropertyVector"><PropertyVector valueX="0" valueY="0" valueZ="2"/></Property><Property name="Cuts" type="App::PropertyIntegerList"><IntegerList count="2"><I v="3"/><I v="5"/></IntegerList></Property><Property name="Short" type="App::PropertyIntegerList"><IntegerList count="2"><I v="3"/></IntegerList></Property><Property name="Length" type="App::PropertyLength"><Float value="12"/></Property><Property name="Enabled" type="App::PropertyBool"><Bool value="true"/></Property><Property name="LabelText" type="App::PropertyString"><String value=" "/></Property><Property name="CustomWidth" type="App::PropertyLength"><Float value="3"/></Property><Property name="CustomAngle" type="App::PropertyAngle"><Float value="90"/></Property><Property name="Unsupported" type="App::PropertyArea"><Float value="5"/></Property><Property name="ExpressionEngine" type="App::PropertyExpressionEngine"><ExpressionEngine count="1"><Expression path="Length" expression="6 mm * 2"/></ExpressionEngine></Property></Properties></Object>
<Object name="Bind"><Properties Count="4"><Property name="Support" type="App::PropertyXLinkSubList"><XLinkSubList count="1"><XLink name="Base" sub="Edge1"/></XLinkSubList></Property><Property name="Offset" type="App::PropertyFloat"><Float value="-2.5"/></Property><Property name="Fuse" type="App::PropertyBool"><Bool value="true"/></Property><Property name="MakeFace" type="App::PropertyBool"><Bool value="false"/></Property></Properties></Object>
<Object name="External"><Properties Count="1"><Property name="Support" type="App::PropertyXLinkSubList"><XLinkSubList count="1"><XLink file="external.FCStd" name="Part" sub="Face1"/></XLinkSubList></Property></Properties></Object>
<Object name="Import"><Properties Count="1"><Property name="FileName" type="App::PropertyString"><String value="source.step"/></Property></Properties></Object>
</ObjectData></Document>"#;
    let result = crate::FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .unwrap();
    let ir = result.ir();
    let feature = |name: &str| {
        ir.design
            .features
            .iter()
            .find(|feature| feature.id.as_str().ends_with(name))
            .unwrap()
    };
    let options = |name: &str| {
        let FeatureOperation::Native { native_options, .. } = &feature(name).definition.operation
        else {
            panic!("native {name}")
        };
        native_options
    };
    let base = options("#Base");
    let length = ir
        .design
        .parameters
        .iter()
        .find(|parameter| {
            parameter.owner
                == Some(cadmpeg_ir::design::parameter::ParameterOwner::Feature(
                    feature("#Base").id.clone(),
                ))
                && parameter
                    .name
                    .as_ref()
                    .is_some_and(|name| name.as_str() == "Length")
        })
        .unwrap();
    assert_eq!(
        base["fcstd:Length"],
        NativeOption::Length(Dimension::Parameter(length.id.clone()))
    );
    let definition = json::to_value(&length.definition).unwrap();
    assert_eq!(definition["kind"], "expression");
    assert_eq!(definition["value"]["kind"], "neutral");
    assert_eq!(definition["value"]["value"]["text"], "6[mm] * 2");
    assert_eq!(
        base["fcstd:Enabled"],
        NativeOption::Bool(Dimension::Literal(true))
    );
    assert_eq!(
        base["fcstd:LabelText"],
        NativeOption::Blank(BlankText::new(" ".to_owned()).unwrap())
    );
    assert!(!base.contains_key("fcstd:Unsupported"));
    assert_eq!(
        json::to_value(&base["fcstd:Axis"]).unwrap(),
        cadmpeg_core::json!({"kind": "vector", "value": {"x": 0.0, "y": 0.0, "z": 2.0}})
    );
    let cut = |count| NativeOption::Integer(Dimension::Literal(count));
    assert_eq!(base["fcstd:Cuts"], NativeOption::List(vec![cut(3), cut(5)]));
    assert!(!base.contains_key("fcstd:Short"));
    assert_eq!(
        base["fcstd:CustomWidth"],
        NativeOption::Length(Dimension::Literal(
            cadmpeg_ir::scalar::Length::new(3.0).unwrap()
        ))
    );
    assert_eq!(
        base["fcstd:CustomAngle"],
        NativeOption::Angle(Dimension::Literal(
            cadmpeg_ir::scalar::Angle::new(std::f64::consts::FRAC_PI_2).unwrap()
        ))
    );
    let link = |name: &str| match &feature(name).definition.operation {
        FeatureOperation::Stored {
            origin: StoredOrigin::Linked(link),
            ..
        } => link,
        _ => panic!("link {name}"),
    };
    assert!(matches!(&link("#Bind").source, Some(selection)
        if matches!(&selection.picks, cadmpeg_ir::design::selection::Picks::Named(picks)
            if matches!(picks.as_slice(), [pick] if matches!(&pick.target,
                cadmpeg_ir::design::selection::PickTarget::Native { within: Some(cadmpeg_ir::design::selection::NativeOwner::Feature(id)) } if id == &feature("#Base").id)))));
    assert!(matches!(
        feature("#Import").definition.operation,
        FeatureOperation::Stored {
            origin: StoredOrigin::Imported {},
            ..
        }
    ));
    for (name, keys) in [
        (
            "#Bind",
            &["fcstd:Fuse", "fcstd:MakeFace", "fcstd:Offset"][..],
        ),
        ("#External", &[]),
        ("#Import", &["fcstd:FileName", "fcstd:format"]),
    ] {
        let FeatureOperation::Stored { native_options, .. } = &feature(name).definition.operation
        else {
            panic!("stored {name}")
        };
        let stated = native_options.keys().map(CodecName::as_str);
        assert_eq!(stated.collect::<Vec<_>>(), keys, "{name}");
    }
    let omitted_code = crate::loss::FreecadLossCode::FeatureNativeValueOmitted
        .note("")
        .code;
    for (name, missing) in [
        ("#Base", "Unsupported"),
        ("#Base", "Short"),
        ("#External", "binder support"),
    ] {
        assert!(result.report().losses.iter().any(|loss| {
            loss.code == omitted_code
                && loss.message.contains(feature(name).id.as_str())
                && loss.message.contains(missing)
        }));
    }
    crate::test_support::test_archive::assert_valid_document(ir);
}

fn native_values(properties: &[&str]) -> (cadmpeg_ir::design::options::NativeOptions, String) {
    use cadmpeg_ir::{Codec, DecodeOptions};

    let document = format!(
        r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2"><Object type="PartDesign::FeatureBase" name="Native"/><Object type="PartDesign::FeatureBase" name="Other"/></Objects>
<ObjectData Count="2">
<Object name="Native"><Properties Count="{}">{}</Properties></Object>
<Object name="Other"><Properties Count="0"/></Object>
</ObjectData></Document>"#,
        properties.len(),
        properties.concat()
    );
    let result = crate::FcstdCodec
        .decode(
            &mut std::io::Cursor::new(archive(&document)),
            &DecodeOptions::default(),
        )
        .unwrap();
    crate::test_support::test_archive::assert_valid_document(result.ir());
    let feature = result
        .ir()
        .design
        .features
        .iter()
        .find(|feature| feature.id.as_str().ends_with("#Native"))
        .unwrap();
    let FeatureOperation::Native { native_options, .. } = &feature.definition.operation else {
        panic!("native")
    };
    let code = crate::loss::FreecadLossCode::FeatureNativeValueOmitted
        .note("")
        .code;
    let named = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == code)
        .map(|loss| loss.message.as_str())
        .collect::<String>();
    (native_options.clone(), named)
}

#[test]
fn native_features_state_their_links() {
    use cadmpeg_ir::design::options::NativeOption;

    let (options, named) = native_values(&[
        r#"<Property name="Tools" type="App::PropertyLinkList"><LinkList count="1"><Link value="Other"/></LinkList></Property>"#,
        r#"<Property name="Target" type="App::PropertyLink"><Link value=""/></Property>"#,
        r#"<Property name="Remote" type="App::PropertyXLink"><XLink file="external.FCStd" name="Part"/></Property>"#,
        r#"<Property name="Support" type="App::PropertyLinkList"><LinkList count="2"><Link value="Other"/></LinkList></Property>"#,
        r#"<Property name="Edges" type="App::PropertyLinkList"><LinkList count="2"><Link value="Other"/></LinkList></Property>"#,
    ]);
    assert_eq!(
        options["fcstd:Tools"],
        NativeOption::List(vec![NativeOption::text("Other")])
    );
    assert_eq!(options["fcstd:Target"], NativeOption::List(Vec::new()));
    assert_eq!(options.len(), 2);
    assert!(named.ends_with(": Support, Edges, Remote are not stated in the design operation."));
}

#[test]
fn native_features_name_each_value_no_option_holds() {
    let placement = |x: u8| {
        format!(
            r#"<PropertyPlacement Px="{x}" Py="0" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property>"#
        )
    };
    let moved = format!(
        r#"<Property name="Moved" type="App::PropertyPlacement">{}"#,
        placement(4)
    );
    let unmoved = format!(
        r#"<Property name="AttachmentOffset" type="App::PropertyPlacement">{}"#,
        placement(0)
    );
    let (options, named) = native_values(&[
        r#"<Property name="Weights" type="App::PropertyFloatList"><FloatList file=""/></Property>"#,
        r#"<Property name="Nodes" type="App::PropertyVectorList"><VectorList file=""/></Property>"#,
        r#"<Property name="Table" type="App::PropertyMap"><Map count="1"><Item key="a" value="b"/></Map></Property>"#,
        r#"<Property name="Proxy" type="App::PropertyPythonObject"><Python value="eyJhIjogMX0=" encoded="yes" module="Gear" class="Spur"/></Property>"#,
        r#"<Property name="ExpressionEngine" type="App::PropertyExpressionEngine"><ExpressionEngine count="0"/></Property>"#,
        r#"<Property name="Twice" type="App::PropertyBool"><Bool value="false"/><Bool value="true"/></Property>"#,
        &moved,
        &unmoved,
    ]);
    assert_eq!(options.len(), 4);
    assert_eq!(
        options["fcstd:Proxy.class"],
        cadmpeg_ir::design::options::NativeOption::text("Spur")
    );
    assert_eq!(
        options["fcstd:Proxy.module"],
        cadmpeg_ir::design::options::NativeOption::text("Gear")
    );
    assert_eq!(
        options["fcstd:Proxy.value"],
        cadmpeg_ir::design::options::NativeOption::text("eyJhIjogMX0=")
    );
    assert_eq!(
        options["fcstd:Proxy.encoded"],
        cadmpeg_ir::design::options::NativeOption::text("yes")
    );
    assert!(named.ends_with(
        ": Moved, Nodes, Table, Twice, Weights are not stated in the design operation."
    ));

    let (options, named) = native_values(&[
        r#"<Property name="Proxy" type="App::PropertyPythonObject"><Python value="bnVsbA==" encoded="yes" module="Gear" class="Spur"/></Property>"#,
    ]);
    assert_eq!(named, "");
    assert!(!options.contains_key(&cadmpeg_ir::codec_name!("fcstd:Proxy.value")));
    assert!(!options.contains_key(&cadmpeg_ir::codec_name!("fcstd:Proxy.encoded")));

    // `ShapeMaterial` states its UUID as text; an image keeps it omitted.
    let (options, named) = native_values(&[
        r#"<Property name="ShapeMaterial" type="Materials::PropertyMaterial"><PropertyMaterial uuid="7f9fd73b-50c9-41d8-b7b2-575a030c1eeb"/></Property>"#,
    ]);
    assert_eq!(named, "");
    assert_eq!(
        options["fcstd:ShapeMaterial"],
        cadmpeg_ir::design::options::NativeOption::text("7f9fd73b-50c9-41d8-b7b2-575a030c1eeb")
    );
    let (_, named) = native_values(&[
        r#"<Property name="ShapeMaterial" type="Materials::PropertyMaterial"><PropertyMaterial uuid="7f9fd73b-50c9-41d8-b7b2-575a030c1eeb" image="tex.png"/></Property>"#,
    ]);
    assert!(named.contains("ShapeMaterial"));
}

#[test]
fn empty_link_part_compound_projects_as_stored_and_body_pad_accepts_part2d_profile() {
    use cadmpeg_ir::design::feature::FeatureOperation;
    use cadmpeg_ir::{Codec, DecodeOptions};

    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="4">
 <Object type="Part::Compound" name="EmptyCompound" id="1"/>
 <Object type="PartDesign::Body" name="Body" id="2"/>
 <Object type="Part::Part2DObjectPython" name="Sprocket" id="3"/>
 <Object type="PartDesign::Pad" name="Pad" id="4"/>
</Objects>
<ObjectData Count="4">
 <Object name="EmptyCompound"><Properties Count="2">
  <Property name="Links" type="App::PropertyLinkList"><LinkList count="0"/></Property>
  <Property name="Shape" type="Part::PropertyPartShape"/>
 </Properties></Object>
 <Object name="Body"><Properties Count="2">
  <Property name="Group" type="App::PropertyLinkList"><LinkList count="2"><Link value="Sprocket"/><Link value="Pad"/></LinkList></Property>
  <Property name="Tip" type="App::PropertyLink"><Link value="Pad"/></Property>
 </Properties></Object>
 <Object name="Sprocket"><Properties Count="1">
  <Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property>
 </Properties></Object>
 <Object name="Pad"><Properties Count="3">
  <Property name="Profile" type="App::PropertyLinkSub"><LinkSub value="Sprocket" count="0"/></Property>
  <Property name="Length" type="App::PropertyLength"><Float value="6"/></Property>
  <Property name="Type" type="App::PropertyEnumeration"><Integer value="0"/></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let decoded = crate::FcstdCodec
        .decode(
            &mut std::io::Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .unwrap();
    let ir = decoded.ir();
    crate::test_support::test_archive::assert_valid_document(ir);
    let compound = ir
        .design
        .features
        .iter()
        .find(|f| f.id.as_str().ends_with("#EmptyCompound"))
        .unwrap();
    assert!(matches!(
        compound.definition.operation,
        FeatureOperation::Stored { .. }
    ));
    let pad = ir
        .design
        .features
        .iter()
        .find(|f| f.id.as_str().ends_with("#Pad"))
        .unwrap();
    assert!(matches!(
        pad.definition.operation,
        FeatureOperation::Extrude(_)
    ));
    assert!(decoded.report().losses.iter().all(|loss| {
        !(loss.code.local_code() == "feature.native-kind-retained"
            && (loss.message.contains("EmptyCompound") || loss.message.contains("#Pad")))
    }));
}

#[test]
fn pad_and_pocket_state_their_profiles_and_bound_extents() {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::ops::shared::{Limit, Span};
    use cadmpeg_ir::design::ops::swept::ExtrudeDirection;
    use cadmpeg_ir::design::options::{Boolean, BooleanOp};
    use cadmpeg_ir::design::parameter::ParameterValue;
    use cadmpeg_ir::design::selection::{PickTarget, Picks};

    let ir = decode(DESIGN_HISTORY, DecodeDepth::Design);
    for (name, sketch_name, length, reversed) in [
        ("Pad", "PadSketch", 10.0, false),
        ("Pocket", "PocketSketch", 6.0, true),
    ] {
        let feature = ir
            .design
            .features
            .iter()
            .find(|feature| feature.id.as_str() == format!("fcstd:design:feature#{name}"))
            .unwrap();
        let FeatureOperation::Extrude(extrude) = &feature.definition.operation else {
            panic!("{name}: {:?}", feature.definition.operation);
        };
        let Picks::Named(picks) = &extrude.profile.picks else {
            panic!("{name}: {:?}", extrude.profile);
        };
        assert!(
            matches!(picks.as_slice(), [pick] if matches!(&pick.target, PickTarget::Sketch(id) if id.as_str() == format!("fcstd:design:sketch#{sketch_name}")))
        );
        assert!(
            matches!(extrude.direction, Some(ExtrudeDirection::ProfileNormal { reversed: Some(Dimension::Literal(value)) }) if value == reversed)
        );
        let Some(Span::Between { start, end }) = &extrude.span else {
            panic!("{name}: {:?}", extrude.span);
        };
        assert!(matches!(start.as_ref(), Limit::AtOrigin));
        let Limit::Amount(Dimension::Parameter(parameter)) = end.as_ref() else {
            panic!("{name}: {end:?}");
        };
        let parameter = ir
            .design
            .parameters
            .iter()
            .find(|value| value.id == *parameter)
            .unwrap();
        assert_eq!(
            parameter
                .name
                .as_ref()
                .map(cadmpeg_core::text::NonBlankString::as_str),
            Some("Length")
        );
        assert!(
            matches!(parameter.value, Some(ParameterValue::Number(value)) if (value.get() - length).abs() < EPS_LENGTH)
        );
        match name {
            "Pad" => assert!(matches!(extrude.output.boolean, Some(Boolean::NewBody))),
            _ => assert!(matches!(
                extrude.output.boolean,
                Some(Boolean::Apply {
                    op: BooleanOp::Cut,
                    ..
                })
            )),
        }
    }
    let (written, _) = cadir_round_trip(&ir);
    assert_eq!(written.design.features, ir.design.features);
}

#[test]
fn patterns_preserve_nonuniform_and_composite_runs() {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::ops::shared::{PatternLayout, Spacing};
    let document = r#"<Document SchemaVersion="4" FileVersion="1"><Objects Count="3"><Object type="PartDesign::Feature" name="Seed"/><Object type="PartDesign::LinearPattern" name="Custom"/><Object type="PartDesign::LinearPattern" name="TwoAxis"/></Objects><ObjectData Count="3"><Object name="Seed"><Properties Count="0"/></Object>
<Object name="Custom"><Properties Count="6"><Property name="Originals" type="App::PropertyLinkList"><LinkList count="1"><Link value="Seed"/></LinkList></Property><Property name="Direction" type="App::PropertyVector"><PropertyVector valueX="1" valueY="0" valueZ="0"/></Property><Property name="Mode" type="App::PropertyEnumeration"><Integer value="1"/></Property><Property name="Offset" type="App::PropertyLength"><Float value="5"/></Property><Property name="Occurrences" type="App::PropertyInteger"><Integer value="3"/></Property><Property name="Spacings" type="App::PropertyFloatList"><FloatList file="Spacings"/></Property></Properties></Object>
<Object name="TwoAxis"><Properties Count="7"><Property name="Originals" type="App::PropertyLinkList"><LinkList count="1"><Link value="Seed"/></LinkList></Property><Property name="Direction" type="App::PropertyVector"><PropertyVector valueX="1" valueY="0" valueZ="0"/></Property><Property name="Length" type="App::PropertyLength"><Float value="4"/></Property><Property name="Occurrences" type="App::PropertyInteger"><Integer value="3"/></Property><Property name="Direction2" type="App::PropertyVector"><PropertyVector valueX="0" valueY="1" valueZ="0"/></Property><Property name="Length2" type="App::PropertyLength"><Float value="6"/></Property><Property name="Occurrences2" type="App::PropertyIntegerConstraint"><Integer value="3"/></Property></Properties></Object></ObjectData></Document>"#;
    let mut spacings = Vec::new();
    spacings.extend_from_slice(&2_u32.to_le_bytes());
    for value in [2.0_f64, 7.0] {
        spacings.extend_from_slice(&value.to_le_bytes());
    }
    let ir = decode(
        &archive_entries(&[
            ("Document.xml", document.as_bytes()),
            ("Spacings", &spacings),
        ]),
        DecodeDepth::Design,
    );
    let operation = |name: &str| {
        &ir.design
            .features
            .iter()
            .find(|f| f.id.as_str().ends_with(name))
            .unwrap()
            .definition
            .operation
    };
    let FeatureOperation::Pattern(pattern) = operation("#Custom") else {
        panic!("custom")
    };
    let PatternLayout::Linear(layout) = &pattern.layout else {
        panic!("linear")
    };
    let Spacing::List(intervals) = &layout.first.run.spacing else {
        panic!("intervals")
    };
    assert!(
        matches!(intervals.as_slice(), [Some(Dimension::Literal(a)), Some(Dimension::Literal(b))] if a.get() == 2.0 && b.get() == 7.0)
    );
    let FeatureOperation::Pattern(pattern) = operation("#TwoAxis") else {
        panic!("two-axis")
    };
    assert!(matches!(&pattern.layout, PatternLayout::Linear(layout) if layout.second.is_some()));
    let (written, _) = cadir_round_trip(&ir);
    assert_eq!(written.design.features, ir.design.features);

    let mut uniform = Vec::new();
    uniform.extend_from_slice(&2_u32.to_le_bytes());
    for value in [5.0_f64, 5.0] {
        uniform.extend_from_slice(&value.to_le_bytes());
    }
    let ir = decode(
        &archive_entries(&[
            ("Document.xml", document.as_bytes()),
            ("Spacings", &uniform),
        ]),
        DecodeDepth::Design,
    );
    let feature = ir
        .design
        .features
        .iter()
        .find(|f| f.id.as_str().ends_with("#Custom"))
        .unwrap();
    let FeatureOperation::Pattern(pattern) = &feature.definition.operation else {
        panic!("pattern")
    };
    let PatternLayout::Linear(layout) = &pattern.layout else {
        panic!("linear")
    };
    assert!(
        matches!(&layout.first.run.spacing, Spacing::List(gaps) if gaps.len() == 2 && gaps.iter().all(|gap| matches!(gap, Some(Dimension::Literal(value)) if value.get() == 5.0)))
    );
}

#[test]
fn multitransform_stage_keeps_typed_link_and_flip() {
    use cadmpeg_ir::design::construction::{InputReference, PostStep};
    use cadmpeg_ir::design::ops::shared::{CompositeStage, PatternLayout};
    use cadmpeg_ir::design::selection::{PickTarget, Picks};
    let document = r#"<Document SchemaVersion="4" FileVersion="1"><Objects Count="5"><Object type="PartDesign::Feature" name="Seed"/><Object type="PartDesign::Plane" name="Plane"/><Object type="PartDesign::LinearPattern" name="Stage"/><Object type="PartDesign::Mirrored" name="Mirror"/><Object type="PartDesign::MultiTransform" name="Multi"/></Objects><ObjectData Count="5">
<Object name="Seed"><Properties Count="0"/></Object><Object name="Plane"><Properties Count="1"><Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="2" Q0="0" Q1="0" Q2="0" Q3="1"/></Property></Properties></Object>
<Object name="Stage"><Properties Count="5"><Property name="Direction" type="App::PropertyLinkSub"><LinkSub value="Plane" count="1"><Sub value=""/></LinkSub></Property><Property name="Reversed" type="App::PropertyBool"><Bool value="true"/></Property><Property name="Mode" type="App::PropertyEnumeration"><Integer value="0"/></Property><Property name="Length" type="App::PropertyLength"><Float value="8"/></Property><Property name="Occurrences" type="App::PropertyInteger"><Integer value="3"/></Property></Properties></Object>
<Object name="Mirror"><Properties Count="1"><Property name="MirrorPlane" type="App::PropertyLinkSub"><LinkSub value="Plane" count="1"><Sub value=""/></LinkSub></Property></Properties></Object>
<Object name="Multi"><Properties Count="2"><Property name="Originals" type="App::PropertyLinkList"><LinkList count="1"><Link value="Seed"/></LinkList></Property><Property name="Transformations" type="App::PropertyLinkList"><LinkList count="2"><Link value="Stage"/><Link value="Mirror"/></LinkList></Property></Properties></Object></ObjectData></Document>"#;
    let ir = decode(&archive(document), DecodeDepth::Design);
    let feature = ir
        .design
        .features
        .iter()
        .find(|f| f.id.as_str().ends_with("#Multi"))
        .unwrap();
    let FeatureOperation::Pattern(pattern) = &feature.definition.operation else {
        panic!("pattern")
    };
    let PatternLayout::Composite(stages) = &pattern.layout else {
        panic!("composite")
    };
    let CompositeStage::Linear(linear) = &stages[0] else {
        panic!("linear")
    };
    assert!(
        matches!(&linear.first.direction.inputs[0].reference, Some(InputReference::Picks(selection)) if matches!(&selection.picks, Picks::Named(picks) if matches!(&picks.as_slice()[0].target, PickTarget::Datum { feature, part: None } if feature.as_str().ends_with("#Plane"))) && selection.native.is_none())
    );
    assert!(matches!(
        linear.first.direction.after.as_slice(),
        [PostStep::Flip(_)]
    ));
    assert!((linear.first.direction.resolved.unwrap().as_raw().z + 1.0).abs() < EPS_AXIS_COMPONENT);
    let CompositeStage::Mirror(mirror) = &stages[1] else {
        panic!("mirror")
    };
    assert!(
        matches!(&mirror.plane.inputs[0].reference, Some(InputReference::Picks(selection)) if matches!(&selection.picks, Picks::Named(picks) if matches!(&picks.as_slice()[0].target, PickTarget::Datum { feature, part: None } if feature.as_str().ends_with("#Plane"))) && selection.native.is_none())
    );
    let plane = mirror.plane.resolved.as_ref().unwrap();
    assert_eq!(
        plane.origin.get(),
        cadmpeg_ir::math::Point3::new(0.0, 0.0, 2.0)
    );
    assert_eq!(
        *plane.normal.as_raw(),
        cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0)
    );
}

#[test]
fn a_mirror_plane_of_a_frame_is_its_xy_plane() {
    use cadmpeg_ir::design::construction::{InputReference, InputRole, Relation, Subject};
    use cadmpeg_ir::design::ops::shared::PatternLayout;
    use cadmpeg_ir::design::selection::{DatumPart, PickTarget, Picks, PrincipalEntity};
    let document = r#"<Document SchemaVersion="4" FileVersion="1"><Objects Count="4"><Object type="PartDesign::Feature" name="Seed"/><Object type="Sketcher::SketchObject" name="Sketch"/><Object type="PartDesign::CoordinateSystem" name="System"/><Object type="PartDesign::Mirrored" name="Mirror"/></Objects><ObjectData Count="4">
<Object name="Seed"><Properties Count="0"/></Object><Object name="Sketch"><Properties Count="0"/></Object><Object name="System"><Properties Count="1"><Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="2" Q0="0" Q1="0" Q2="0" Q3="1"/></Property></Properties></Object>
<Object name="Mirror"><Properties Count="2"><Property name="Originals" type="App::PropertyLinkList"><LinkList count="1"><Link value="Seed"/></LinkList></Property><Property name="MirrorPlane" type="App::PropertyLinkSub"><LinkSub value="PLANE" count="1"><Sub value="PART"/></LinkSub></Property></Properties></Object></ObjectData></Document>"#;
    for (plane, part, entity) in [
        ("Sketch", "", PrincipalEntity::XyPlane),
        ("Sketch", "N_Axis", PrincipalEntity::XyPlane),
        ("Sketch", "H_Axis", PrincipalEntity::XAxis),
        ("System", "", PrincipalEntity::XyPlane),
        ("System", "XZ_Plane", PrincipalEntity::XzPlane),
    ] {
        let document = document.replace("PLANE", plane).replace("PART", part);
        let ir = decode(&archive(&document), DecodeDepth::Design);
        let mirror = ir
            .design
            .features
            .iter()
            .find(|feature| feature.id.as_str().ends_with("#Mirror"))
            .unwrap();
        let FeatureOperation::Pattern(pattern) = &mirror.definition.operation else {
            panic!("{plane}.{part}: pattern")
        };
        let PatternLayout::Mirror(layout) = &pattern.layout else {
            panic!("{plane}.{part}: mirror")
        };
        let [input] = layout.plane.inputs.as_slice() else {
            panic!("{plane}.{part}: one input")
        };
        assert_eq!(
            input.role,
            Some(InputRole {
                subject: Subject::Whole,
                relation: Relation::Coincident
            })
        );
        let Some(InputReference::Picks(selection)) = &input.reference else {
            panic!("{plane}.{part}: picks")
        };
        let Picks::Named(picks) = &selection.picks else {
            panic!("{plane}.{part}: named picks")
        };
        let picked = match &picks.as_slice()[0].target {
            PickTarget::SketchFrame { entity, .. }
            | PickTarget::Datum {
                part: Some(DatumPart::Principal(entity)),
                ..
            } => *entity,
            target => panic!("{plane}.{part}: {target:?}"),
        };
        assert_eq!(picked, entity, "{plane}.{part}");
        let report = cadmpeg_check::validate::validate_neutral(&ir).unwrap();
        assert!(report.is_ok(), "{plane}.{part}: {report:#?}");
    }
}

#[test]
fn patterns_state_seeds_runs_and_reference_geometry() {
    use cadmpeg_ir::design::construction::{InputRole, Relation, Subject};
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::ops::body::PatternSeeds;
    use cadmpeg_ir::design::ops::shared::{PatternLayout, Spacing};
    use cadmpeg_ir::design::selection::{PickTarget, Picks};
    let document = r#"<Document SchemaVersion="4" FileVersion="1"><Objects Count="6"><Object type="PartDesign::Feature" name="Seed"/><Object type="PartDesign::Plane" name="Plane"/><Object type="PartDesign::LinearPattern" name="Linear"/><Object type="PartDesign::PolarPattern" name="Polar"/><Object type="PartDesign::Mirrored" name="Mirror"/><Object type="PartDesign::Scaled" name="Scale"/></Objects><ObjectData Count="6">
<Object name="Seed"><Properties Count="0"/></Object><Object name="Plane"><Properties Count="1"><Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="2" Q0="0" Q1="0" Q2="0" Q3="1"/></Property></Properties></Object>
<Object name="Linear"><Properties Count="4"><Property name="Originals" type="App::PropertyLinkList"><LinkList count="1"><Link value="Seed"/></LinkList></Property><Property name="Direction" type="App::PropertyVector"><PropertyVector valueX="1" valueY="0" valueZ="0"/></Property><Property name="Length" type="App::PropertyLength"><Float value="12"/></Property><Property name="Occurrences" type="App::PropertyInteger"><Integer value="4"/></Property></Properties></Object>
<Object name="Polar"><Properties Count="4"><Property name="Originals" type="App::PropertyLinkList"><LinkList count="1"><Link value="Seed"/></LinkList></Property><Property name="Axis" type="App::PropertyVector"><PropertyVector valueX="0" valueY="0" valueZ="1"/></Property><Property name="Angle" type="App::PropertyAngle"><Float value="180"/></Property><Property name="Occurrences" type="App::PropertyInteger"><Integer value="3"/></Property></Properties></Object>
<Object name="Mirror"><Properties Count="2"><Property name="Originals" type="App::PropertyLinkList"><LinkList count="1"><Link value="Seed"/></LinkList></Property><Property name="MirrorPlane" type="App::PropertyLinkSub"><LinkSub value="Plane" count="1"><Sub value=""/></LinkSub></Property></Properties></Object>
<Object name="Scale"><Properties Count="3"><Property name="Originals" type="App::PropertyLinkList"><LinkList count="1"><Link value="Seed"/></LinkList></Property><Property name="Factor" type="App::PropertyFloat"><Float value="2"/></Property><Property name="Occurrences" type="App::PropertyInteger"><Integer value="3"/></Property></Properties></Object></ObjectData></Document>"#;
    let ir = decode(&archive(document), DecodeDepth::Design);
    let operation = |name: &str| {
        &ir.design
            .features
            .iter()
            .find(|f| f.id.as_str().ends_with(name))
            .unwrap()
            .definition
            .operation
    };
    for name in ["#Linear", "#Polar", "#Mirror", "#Scale"] {
        let FeatureOperation::Pattern(pattern) = operation(name) else {
            panic!("{name}")
        };
        let PatternSeeds::Features { features, .. } = &pattern.seeds else {
            panic!("seeds")
        };
        assert!(
            matches!(&features.picks, Picks::Named(picks) if matches!(&picks.as_slice()[0].target, PickTarget::FeatureResult(id) if id.as_str().ends_with("#Seed")))
        );
    }
    let FeatureOperation::Pattern(pattern) = operation("#Linear") else {
        panic!("unexpected branch")
    };
    let PatternLayout::Linear(layout) = &pattern.layout else {
        panic!("linear")
    };
    assert!(matches!(
        layout.first.run.spacing,
        Spacing::Span {
            count: Some(Dimension::Parameter(_)),
            span: Some(Dimension::Parameter(_))
        }
    ));
    let FeatureOperation::Pattern(pattern) = operation("#Polar") else {
        panic!("unexpected branch")
    };
    assert!(
        matches!(&pattern.layout, PatternLayout::Circular(layout) if matches!(layout.angular.spacing, Spacing::Span { count: Some(Dimension::Parameter(_)), span: Some(Dimension::Parameter(_)) }))
    );
    let FeatureOperation::Pattern(pattern) = operation("#Mirror") else {
        panic!("unexpected branch")
    };
    assert!(
        matches!(&pattern.layout, PatternLayout::Mirror(layout) if matches!(&layout.plane.inputs[..], [input] if input.role == Some(InputRole { subject: Subject::Whole, relation: Relation::Coincident })))
    );
    let FeatureOperation::Pattern(pattern) = operation("#Scale") else {
        panic!("unexpected branch")
    };
    assert!(
        matches!(&pattern.layout, PatternLayout::Scale(layout) if matches!(layout.factor, Some(Dimension::Parameter(_))))
    );
    let (written, _) = cadir_round_trip(&ir);
    assert_eq!(written.design.features, ir.design.features);

    let periodic = document
        .replace("<Float value=\"12\"/>", "<Float value=\"10\"/>")
        .replace("<Float value=\"180\"/>", "<Float value=\"360\"/>");
    let periodic_ir = decode(&archive(&periodic), DecodeDepth::Design);
    for name in ["#Linear", "#Polar"] {
        let feature = periodic_ir
            .design
            .features
            .iter()
            .find(|f| f.id.as_str().ends_with(name))
            .unwrap();
        let FeatureOperation::Pattern(pattern) = &feature.definition.operation else {
            panic!("pattern")
        };
        assert!(pattern.native_options.is_empty());
        let span = match &pattern.layout {
            PatternLayout::Linear(layout) => match &layout.first.run.spacing {
                Spacing::Span {
                    span: Some(Dimension::Parameter(id)),
                    ..
                } => id,
                _ => panic!("length binding"),
            },
            PatternLayout::Circular(layout) => match &layout.angular.spacing {
                Spacing::Span {
                    span: Some(Dimension::Parameter(id)),
                    ..
                } => id,
                _ => panic!("angle binding"),
            },
            _ => panic!("pattern layout"),
        };
        let parameter = periodic_ir
            .design
            .parameters
            .iter()
            .find(|p| p.id == *span)
            .unwrap();
        assert_eq!(
            parameter.name.as_ref().unwrap().as_str(),
            if name == "#Linear" { "Length" } else { "Angle" }
        );
    }
    let linked = document
        .replace("<Property name=\"Direction\" type=\"App::PropertyVector\"><PropertyVector valueX=\"1\" valueY=\"0\" valueZ=\"0\"/></Property>", "<Property name=\"Direction\" type=\"App::PropertyLinkSub\"><LinkSub value=\"Plane\" count=\"1\"><Sub value=\"\"/></LinkSub></Property><Property name=\"Reversed\" type=\"App::PropertyBool\"><Bool value=\"true\"/></Property>")
        .replace("<Property name=\"Axis\" type=\"App::PropertyVector\"><PropertyVector valueX=\"0\" valueY=\"0\" valueZ=\"1\"/></Property>", "<Property name=\"Axis\" type=\"App::PropertyLinkSub\"><LinkSub value=\"Plane\" count=\"1\"><Sub value=\"\"/></LinkSub></Property><Property name=\"Reversed\" type=\"App::PropertyBool\"><Bool value=\"true\"/></Property>")
        .replace("<Object name=\"Linear\"><Properties Count=\"4\">", "<Object name=\"Linear\"><Properties Count=\"5\">")
        .replace("<Object name=\"Polar\"><Properties Count=\"4\">", "<Object name=\"Polar\"><Properties Count=\"5\">");
    let linked_ir = decode(&archive(&linked), DecodeDepth::Design);
    for (name, property) in [("#Linear", ":Direction"), ("#Polar", ":Axis")] {
        let feature = linked_ir
            .design
            .features
            .iter()
            .find(|f| f.id.as_str().ends_with(name))
            .unwrap();
        let FeatureOperation::Pattern(pattern) = &feature.definition.operation else {
            panic!("pattern")
        };
        let (inputs, after, z) = match &pattern.layout {
            PatternLayout::Linear(layout) => (
                &layout.first.direction.inputs,
                &layout.first.direction.after,
                layout.first.direction.resolved.unwrap().as_raw().z,
            ),
            PatternLayout::Circular(layout) => (
                &layout.axis.inputs,
                &layout.axis.after,
                layout.axis.resolved.as_ref().unwrap().direction.as_raw().z,
            ),
            _ => panic!("layout"),
        };
        assert!(matches!(
            after.as_slice(),
            [cadmpeg_ir::design::construction::PostStep::Flip(_)]
        ));
        assert!((z + 1.0).abs() < EPS_AXIS_COMPONENT);
        assert!(
            matches!(&inputs[0].reference, Some(cadmpeg_ir::design::construction::InputReference::Picks(selection)) if matches!(&selection.picks, Picks::Named(picks) if matches!(&picks.as_slice()[0].target, PickTarget::Datum { feature, part: None } if feature.as_str().ends_with("#Plane"))) && selection.native.as_ref().unwrap().iter().any(|id| id.ends_with(property)))
        );
    }
    let feature = linked_ir
        .design
        .features
        .iter()
        .find(|f| f.id.as_str().ends_with("#Mirror"))
        .unwrap();
    let FeatureOperation::Pattern(pattern) = &feature.definition.operation else {
        panic!("pattern")
    };
    let PatternLayout::Mirror(mirror) = &pattern.layout else {
        panic!("mirror")
    };
    assert!(
        matches!(&mirror.plane.inputs[0].reference, Some(cadmpeg_ir::design::construction::InputReference::Picks(selection)) if matches!(&selection.picks, Picks::Named(picks) if matches!(&picks.as_slice()[0].target, PickTarget::Datum { feature, part: None } if feature.as_str().ends_with("#Plane"))) && selection.native.as_ref().unwrap().iter().any(|id| id.ends_with(":MirrorPlane")))
    );
    let plane = mirror.plane.resolved.as_ref().unwrap();
    assert_eq!(
        plane.origin.get(),
        cadmpeg_ir::math::Point3::new(0.0, 0.0, 2.0)
    );
    assert_eq!(
        *plane.normal.as_raw(),
        cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0)
    );

    let offset_mode = document.replace(
        "<Object name=\"Linear\"><Properties Count=\"4\">",
        "<Object name=\"Linear\"><Properties Count=\"6\"><Property name=\"Mode\" type=\"App::PropertyEnumeration\"><Integer value=\"1\"/></Property><Property name=\"Offset\" type=\"App::PropertyLength\"><Float value=\"4\"/></Property>",
    );
    let ir = decode(&archive(&offset_mode), DecodeDepth::Design);
    let feature = ir
        .design
        .features
        .iter()
        .find(|f| f.id.as_str().ends_with("#Linear"))
        .unwrap();
    let FeatureOperation::Pattern(pattern) = &feature.definition.operation else {
        panic!("pattern")
    };
    let PatternLayout::Linear(layout) = &pattern.layout else {
        panic!("linear")
    };
    let Spacing::Pitch {
        pitch: Some(Dimension::Parameter(id)),
        ..
    } = &layout.first.run.spacing
    else {
        panic!("offset pitch")
    };
    assert_eq!(
        ir.design
            .parameters
            .iter()
            .find(|p| p.id == *id)
            .unwrap()
            .name
            .as_ref()
            .unwrap()
            .as_str(),
        "Offset"
    );
}

#[test]
fn hole_states_counterdrill_thread_and_depth() {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::ops::dressup::{
        DepthTo, HoleBottom, HoleHead, HolePositions, HoleShape, ThreadLength,
    };
    use cadmpeg_ir::design::ops::shared::Limit;
    use cadmpeg_ir::design::options::Hand;
    use cadmpeg_ir::design::selection::{PickTarget, Picks};
    let document = r#"<Document SchemaVersion="4" FileVersion="1"><Objects Count="2"><Object type="Sketcher::SketchObject" name="Locations"/><Object type="PartDesign::Hole" name="Hole"/></Objects><ObjectData Count="2">
<Object name="Locations"><Properties Count="1"><Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property></Properties></Object>
<Object name="Hole"><Properties Count="19"><Property name="Profile" type="App::PropertyLink"><Link value="Locations"/></Property><Property name="BaseProfileType" type="App::PropertyInteger"><Integer value="7"/></Property><Property name="Diameter" type="App::PropertyLength"><Float value="6.8"/></Property><Property name="HoleCutType" type="App::PropertyEnumeration"><Integer value="3"/></Property><Property name="HoleCutDiameter" type="App::PropertyLength"><Float value="12"/></Property><Property name="HoleCutDepth" type="App::PropertyLength"><Float value="2"/></Property><Property name="HoleCutCountersinkAngle" type="App::PropertyAngle"><Float value="90"/></Property><Property name="DepthType" type="App::PropertyEnumeration"><Integer value="1"/></Property><Property name="DrillPoint" type="App::PropertyEnumeration"><Integer value="1"/></Property><Property name="DrillPointAngle" type="App::PropertyAngle"><Float value="118"/></Property><Property name="DrillForDepth" type="App::PropertyBool"><Bool value="true"/></Property><Property name="Tapered" type="App::PropertyBool"><Bool value="true"/></Property><Property name="TaperedAngle" type="App::PropertyAngle"><Float value="60"/></Property><Property name="ThreadType" type="App::PropertyEnumeration"><Integer value="1"/></Property><Property name="ThreadSize" type="App::PropertyEnumeration"><Integer value="0" CustomEnum="true"/><CustomEnumList count="1"><Enum value="M8"/></CustomEnumList></Property><Property name="Threaded" type="App::PropertyBool"><Bool value="true"/></Property><Property name="ThreadPitch" type="App::PropertyLength"><Float value="1.25"/></Property><Property name="ThreadDirection" type="App::PropertyEnumeration"><Integer value="1"/></Property><Property name="ThreadDepthType" type="App::PropertyEnumeration"><Integer value="0"/></Property></Properties></Object></ObjectData></Document>"#;
    let ir = decode(&archive(document), DecodeDepth::Design);
    let feature = ir
        .design
        .features
        .iter()
        .find(|f| f.id.as_str().ends_with("#Hole"))
        .unwrap();
    let FeatureOperation::Hole(value) = &feature.definition.operation else {
        panic!("hole")
    };
    let HolePositions::Points { points, centers } = &value.positions else {
        panic!("positions")
    };
    assert!(
        matches!(&points.picks, Picks::Named(picks) if matches!(&picks.as_slice()[0].target, PickTarget::Sketch(id) if id.as_str().ends_with("#Locations")))
    );
    assert_eq!(centers.as_ref().unwrap().len(), 3);
    assert!(matches!(value.extent, Some(Limit::ThroughAll)));
    let HoleShape::Bore(bore) = &value.shape else {
        panic!("bore")
    };
    assert!(matches!(bore.diameter, Some(Dimension::Parameter(_))));
    assert!(matches!(bore.head, Some(HoleHead::Counterdrill { .. })));
    assert!(matches!(
        bore.bottom,
        Some(HoleBottom::DrillPoint {
            depth_to: Some(DepthTo::Tip),
            ..
        })
    ));
    assert!(
        matches!(bore.taper, Some(Dimension::Literal(angle)) if (angle.get() - 30f64.to_radians()).abs() < EPS_ANGLE_LOOSE)
    );
    let thread = value.thread.as_ref().unwrap();
    assert_eq!(thread.hand, Some(Hand::Left));
    assert!(matches!(thread.length, Some(ThreadLength::Full)));
    assert!(thread.standard.as_ref().unwrap().size.is_some());
    let (written, _) = cadir_round_trip(&ir);
    assert_eq!(written.design.features, ir.design.features);
    let clearance = document
        .replace("Count=\"19\">", "Count=\"21\"><Property name=\"Depth\" type=\"App::PropertyLength\"><Float value=\"10\"/></Property><Property name=\"Reversed\" type=\"App::PropertyBool\"><Bool value=\"true\"/></Property>")
        .replace("name=\"BaseProfileType\" type=\"App::PropertyInteger\"><Integer value=\"7\"", "name=\"BaseProfileType\" type=\"App::PropertyInteger\"><Integer value=\"2\"")
        .replace("name=\"HoleCutType\" type=\"App::PropertyEnumeration\"><Integer value=\"3\"", "name=\"HoleCutType\" type=\"App::PropertyEnumeration\"><Integer value=\"0\"")
        .replace("name=\"DepthType\" type=\"App::PropertyEnumeration\"><Integer value=\"1\"", "name=\"DepthType\" type=\"App::PropertyEnumeration\"><Integer value=\"0\"")
        .replace("name=\"Threaded\" type=\"App::PropertyBool\"><Bool value=\"true\"", "name=\"Threaded\" type=\"App::PropertyBool\"><Bool value=\"false\"")
        .replace("name=\"Tapered\" type=\"App::PropertyBool\"><Bool value=\"true\"", "name=\"Tapered\" type=\"App::PropertyBool\"><Bool value=\"false\"");
    let ir = decode(&archive(&clearance), DecodeDepth::Design);
    let feature = ir
        .design
        .features
        .iter()
        .find(|f| f.id.as_str().ends_with("#Hole"))
        .unwrap();
    let FeatureOperation::Hole(value) = &feature.definition.operation else {
        panic!("clearance hole")
    };
    assert!(value.standard.is_some() && value.thread.is_none());
    assert!(matches!(
        value.extent,
        Some(Limit::Amount(Dimension::Parameter(_)))
    ));
    assert!(
        matches!(&value.shape, HoleShape::Bore(bore) if matches!(bore.head, Some(HoleHead::Plain)) && bore.taper.is_none())
    );
    assert!(
        value
            .direction
            .as_ref()
            .unwrap()
            .resolved
            .unwrap()
            .as_raw()
            .z
            > 0.0
    );
    let blank = document.replace("<Enum value=\"M8\"/>", "<Enum value=\"\"/>");
    let ir = decode(&archive(&blank), DecodeDepth::Design);
    let feature = ir
        .design
        .features
        .iter()
        .find(|f| f.id.as_str().ends_with("#Hole"))
        .unwrap();
    let FeatureOperation::Hole(value) = &feature.definition.operation else {
        panic!("hole")
    };
    assert!(matches!(
        value
            .native_options
            .get(&cadmpeg_ir::codec_name!("fcstd:ThreadSize")),
        Some(cadmpeg_ir::design::options::NativeOption::Blank(_))
    ));
}

#[test]
fn draft_states_faces_neutral_plane_pull_and_angle() {
    use cadmpeg_ir::design::construction::{InputReference, PostStep, Relation};
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::ops::dressup::DraftAngle;
    let document = r#"<Document SchemaVersion="4" FileVersion="1"><Objects Count="4"><Object type="Part::Box" name="Base"/><Object type="PartDesign::Plane" name="Neutral"/><Object type="PartDesign::Line" name="Pull"/><Object type="PartDesign::Draft" name="Draft"/></Objects><ObjectData Count="4">
<Object name="Base"><Properties Count="3"><Property name="Length" type="App::PropertyLength"><Float value="10"/></Property><Property name="Width" type="App::PropertyLength"><Float value="10"/></Property><Property name="Height" type="App::PropertyLength"><Float value="10"/></Property></Properties></Object>
<Object name="Neutral"><Properties Count="1"><Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="2" Q0="0" Q1="0" Q2="0" Q3="1"/></Property></Properties></Object>
<Object name="Pull"><Properties Count="1"><Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="0" Q0="0.7071067811865476" Q1="0" Q2="0" Q3="0.7071067811865476"/></Property></Properties></Object>
<Object name="Draft"><Properties Count="5"><Property name="Base" type="App::PropertyLinkSub"><LinkSub value="Base" count="1"><Sub value="Face1 Face3"/></LinkSub></Property><Property name="NeutralPlane" type="App::PropertyLinkSub"><LinkSub value="Neutral" count="1"><Sub value=""/></LinkSub></Property><Property name="PullDirection" type="App::PropertyLinkSub"><LinkSub value="Pull" count="1"><Sub value=""/></LinkSub></Property><Property name="Angle" type="App::PropertyAngle"><Float value="5"/></Property><Property name="Reversed" type="App::PropertyBool"><Bool value="true"/></Property></Properties></Object></ObjectData></Document>"#;
    let ir = decode(&archive(document), DecodeDepth::Design);
    let feature = ir
        .design
        .features
        .iter()
        .find(|f| f.id.as_str().ends_with("#Draft"))
        .unwrap();
    let FeatureOperation::Draft(value) = &feature.definition.operation else {
        panic!("draft")
    };
    assert_eq!(value.sets.len(), 1);
    let faces = value.sets[0].faces.as_ref().unwrap();
    assert!(faces
        .native
        .as_ref()
        .unwrap()
        .iter()
        .any(|n| n.ends_with(":Base")));
    assert!(matches!(
        &value.sets[0].angle,
        Some(DraftAngle::One(Dimension::Parameter(_)))
    ));
    let plane = value.neutral.as_ref().unwrap();
    assert!(
        matches!(&plane.inputs[0].reference, Some(InputReference::Picks(picks)) if picks.native.as_ref().unwrap().iter().any(|n| n.ends_with(":NeutralPlane")))
    );
    let pull = value.pull.as_ref().unwrap();
    assert!(
        matches!(&pull.inputs[0].role, Some(role) if matches!(role.relation, Relation::Parallel))
    );
    assert!((pull.resolved.unwrap().as_raw().y - 1.0).abs() < EPS_AXIS_COMPONENT);
    assert!(matches!(pull.after.as_slice(), [PostStep::Flip(_)]));
    assert!(!value
        .native_options
        .contains_key(&cadmpeg_ir::codec_name!("fcstd:Reversed")));
    let unread_document = document.replace(
        "<LinkSub value=\"Pull\" count=\"1\">",
        "<LinkSub value=\"Missing\" count=\"1\">",
    );
    let unread_ir = decode(&archive(&unread_document), DecodeDepth::Design);
    let unread_feature = unread_ir
        .design
        .features
        .iter()
        .find(|f| f.id.as_str().ends_with("#Draft"))
        .unwrap();
    let FeatureOperation::Draft(unread_draft) = &unread_feature.definition.operation else {
        panic!("draft")
    };
    let unread_pull = unread_draft.pull.as_ref().unwrap();
    assert!(unread_pull.resolved.is_none());
    assert!(matches!(unread_pull.after.as_slice(), [PostStep::Flip(_)]));
    assert!(!unread_pull.inputs.is_empty());
    let (written, _) = cadir_round_trip(&ir);
    assert_eq!(written.design.features, ir.design.features);
}

#[test]
fn body_boolean_uses_input_target_and_keeps_tool_selection() {
    use cadmpeg_ir::design::options::BooleanOp;
    use cadmpeg_ir::design::selection::{Anchor, PickTarget, Picks};
    let document = r#"<Document SchemaVersion="4" FileVersion="1"><Objects Count="4"><Object type="PartDesign::Body" name="Body"/><Object type="Part::Feature" name="Base"/><Object type="Part::Feature" name="Tool"/><Object type="PartDesign::Boolean" name="Boolean"/></Objects><ObjectData Count="4">
<Object name="Body"><Properties Count="1"><Property name="Group" type="App::PropertyLinkList"><LinkList count="2"><Link value="Base"/><Link value="Boolean"/></LinkList></Property></Properties></Object>
<Object name="Base"><Properties Count="0"/></Object><Object name="Tool"><Properties Count="0"/></Object>
<Object name="Boolean"><Properties Count="3"><Property name="BaseFeature" type="App::PropertyLink"><Link value="Base"/></Property><Property name="Group" type="App::PropertyLinkList"><LinkList count="1"><Link value="Tool"/></LinkList></Property><Property name="Type" type="App::PropertyEnumeration"><Integer value="1"/></Property></Properties></Object></ObjectData></Document>"#;
    let ir = decode(&archive(document), DecodeDepth::Design);
    let feature = ir
        .design
        .features
        .iter()
        .find(|f| f.id.as_str().ends_with("#Boolean"))
        .unwrap();
    let FeatureOperation::Combine(value) = &feature.definition.operation else {
        panic!("boolean")
    };
    assert_eq!(value.op, Some(BooleanOp::Cut));
    let target = value.target.as_ref().unwrap();
    assert!(matches!(target.at, Anchor::Input));
    assert!(matches!(value.tools.at, Anchor::Current));
    assert!(
        matches!(&target.picks, Picks::Named(picks) if matches!(&picks.as_slice()[0].target, PickTarget::FeatureResult(id) if id.as_str().ends_with("#Base")))
    );
    assert!(
        matches!(&value.tools.picks, Picks::Named(picks) if matches!(&picks.as_slice()[0].target, PickTarget::FeatureResult(id) if id.as_str().ends_with("#Tool")))
    );
    let (written, _) = cadir_round_trip(&ir);
    assert_eq!(written.design.features, ir.design.features);
}

#[test]
fn boolean_combines_state_target_and_ordered_tools() {
    use cadmpeg_ir::design::ops::shared::ToolDisposition;
    use cadmpeg_ir::design::options::BooleanOp;
    use cadmpeg_ir::design::selection::{PickTarget, Picks};

    let box_properties = r#"<Property name="Length" type="App::PropertyLength"><Float value="10"/></Property><Property name="Width" type="App::PropertyLength"><Float value="10"/></Property><Property name="Height" type="App::PropertyLength"><Float value="10"/></Property>"#;
    let document = format!(
        r#"<Document SchemaVersion="4" FileVersion="1"><Objects Count="5"><Object type="Part::Box" name="A"/><Object type="Part::Box" name="B"/><Object type="Part::Box" name="C"/><Object type="Part::Cut" name="Cut"/><Object type="Part::MultiFuse" name="Fuse"/></Objects><ObjectData Count="5">
<Object name="A"><Properties Count="3">{box_properties}</Properties></Object><Object name="B"><Properties Count="3">{box_properties}</Properties></Object><Object name="C"><Properties Count="3">{box_properties}</Properties></Object>
<Object name="Cut"><Properties Count="2"><Property name="Base" type="App::PropertyLink"><Link value="A"/></Property><Property name="Tool" type="App::PropertyLink"><Link value="B"/></Property></Properties></Object>
<Object name="Fuse"><Properties Count="1"><Property name="Shapes" type="App::PropertyLinkList"><LinkList count="3"><Link value="A"/><Link value="C"/><Link value="B"/></LinkList></Property></Properties></Object></ObjectData></Document>"#
    );
    let ir = decode(&archive(&document), DecodeDepth::Design);
    for (name, op, expected) in [
        ("#Cut", BooleanOp::Cut, vec!["#B"]),
        ("#Fuse", BooleanOp::Join, vec!["#A", "#C", "#B"]),
    ] {
        let feature = ir
            .design
            .features
            .iter()
            .find(|f| f.id.as_str().ends_with(name))
            .unwrap();
        let FeatureOperation::Combine(value) = &feature.definition.operation else {
            panic!("{name}")
        };
        assert_eq!(value.op, Some(op));
        assert_eq!(value.tools_after, Some(ToolDisposition::Kept));
        if name == "#Cut" {
            let Picks::Named(target) = &value.target.as_ref().unwrap().picks else {
                panic!("target")
            };
            assert!(
                matches!(&target.as_slice()[0].target, PickTarget::FeatureResult(id) if id.as_str().ends_with("#A"))
            );
        } else {
            assert!(value.target.is_none());
        }
        let Picks::Named(tools) = &value.tools.picks else {
            panic!("tools")
        };
        assert_eq!(tools.as_slice().len(), expected.len());
        for (picked, suffix) in tools.as_slice().iter().zip(expected) {
            assert!(
                matches!(&picked.target, PickTarget::FeatureResult(id) if id.as_str().ends_with(suffix))
            );
        }
    }
    let (written, _) = cadir_round_trip(&ir);
    assert_eq!(written.design.features, ir.design.features);
}

#[test]
fn primitive_shapes_preserve_their_released_forms() {
    use cadmpeg_ir::design::ops::swept::PrimitiveShape;
    use std::fmt::Write as _;
    let shapes = [
        ("Cylinder", "Radius=2 Height=5 Angle=180"),
        ("Cone", "Radius1=3 Radius2=0 Height=6 Angle=270"),
        ("Sphere", "Radius=4 Angle1=-60 Angle2=60 Angle3=180"),
        (
            "Ellipsoid",
            "Radius1=4 Radius2=3 Radius3=2 Angle1=-60 Angle2=60 Angle3=180",
        ),
        (
            "Torus",
            "Radius1=8 Radius2=2 Angle1=-30 Angle2=60 Angle3=180",
        ),
        ("Prism", "Polygon=6 Circumradius=3 Height=5"),
        (
            "Wedge",
            "Xmin=0 Ymin=0 Zmin=0 X2min=1 Z2min=1 Xmax=4 Ymax=5 Zmax=6 X2max=3 Z2max=4",
        ),
    ];
    let mut objects = String::new();
    let mut data = String::new();
    for (name, values) in shapes {
        write!(objects, "<Object type=\"Part::{name}\" name=\"{name}\"/>").unwrap();
        write!(data, "<Object name=\"{name}\"><Properties>").unwrap();
        for entry in values.split_whitespace() {
            let (key, value) = entry.split_once('=').unwrap();
            if key == "Polygon" {
                write!(data, "<Property name=\"{key}\" type=\"App::PropertyInteger\"><Integer value=\"{value}\"/></Property>").unwrap();
            } else {
                let kind = if key.starts_with("Angle") {
                    "Angle"
                } else {
                    "Length"
                };
                write!(data, "<Property name=\"{key}\" type=\"App::Property{kind}\"><Float value=\"{value}\"/></Property>").unwrap();
            }
        }
        data.push_str("</Properties></Object>");
    }
    let document = format!("<Document SchemaVersion=\"4\" FileVersion=\"1\"><Objects>{objects}</Objects><ObjectData>{data}</ObjectData></Document>");
    let ir = decode(&archive(&document), DecodeDepth::Design);
    for (name, _) in shapes {
        let feature = ir
            .design
            .features
            .iter()
            .find(|f| f.id.as_str().ends_with(&format!("#{name}")))
            .unwrap();
        let FeatureOperation::Primitive(value) = &feature.definition.operation else {
            panic!("{name}")
        };
        assert!(matches!(
            (name, &value.shape),
            ("Cylinder", PrimitiveShape::Cylinder { .. })
                | ("Cone", PrimitiveShape::Cone { .. })
                | ("Sphere", PrimitiveShape::Sphere { .. })
                | ("Ellipsoid", PrimitiveShape::Ellipsoid { .. })
                | ("Torus", PrimitiveShape::Torus { .. })
                | ("Prism", PrimitiveShape::Prism { .. })
                | ("Wedge", PrimitiveShape::Wedge { .. })
        ));
    }
    let torus = ir
        .design
        .features
        .iter()
        .find(|feature| feature.id.as_str().ends_with("#Torus"))
        .unwrap();
    let FeatureOperation::Primitive(primitive) = &torus.definition.operation else {
        panic!("torus")
    };
    let PrimitiveShape::Torus {
        latitudes: Some(latitudes),
        ..
    } = &primitive.shape
    else {
        panic!("torus bounds")
    };
    for (dimension, name) in latitudes.iter().zip(["Angle2", "Angle1"]) {
        let Some(cadmpeg_ir::design::dimension::Dimension::Negated(id)) = dimension else {
            panic!("negated binding")
        };
        assert!(ir
            .design
            .parameters
            .iter()
            .any(|parameter| &parameter.id == id
                && parameter
                    .name
                    .as_ref()
                    .is_some_and(|value| value.as_str() == name)));
    }
    let (written, _) = cadir_round_trip(&ir);
    assert_eq!(written.design.features, ir.design.features);
}

#[test]
fn primitives_and_lofts_state_released_operands() {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::ops::swept::{PrimitiveShape, SectionForm};
    use cadmpeg_ir::design::selection::{PickTarget, Picks};

    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="4"><Object type="Sketcher::SketchObject" name="S1"/><Object type="Sketcher::SketchObject" name="S2"/><Object type="Part::Box" name="Box"/><Object type="Part::Loft" name="Loft"/></Objects>
<ObjectData Count="4"><Object name="S1"><Properties Count="0"/></Object><Object name="S2"><Properties Count="0"/></Object>
<Object name="Box"><Properties Count="3"><Property name="Length" type="App::PropertyLength"><Float value="10"/></Property><Property name="Width" type="App::PropertyLength"><Float value="20"/></Property><Property name="Height" type="App::PropertyLength"><Float value="30"/></Property></Properties></Object>
<Object name="Loft"><Properties Count="4"><Property name="Sections" type="App::PropertyLinkList"><LinkList count="2"><Link value="S1"/><Link value="S2"/></LinkList></Property><Property name="Solid" type="App::PropertyBool"><Bool value="false"/></Property><Property name="Ruled" type="App::PropertyBool"><Bool value="true"/></Property><Property name="MaxDegree" type="App::PropertyInteger"><Integer value="7"/></Property></Properties></Object></ObjectData></Document>"#;
    let ir = decode(&archive(document), DecodeDepth::Design);
    let operation = |name: &str| {
        &ir.design
            .features
            .iter()
            .find(|f| f.id.as_str().ends_with(name))
            .unwrap()
            .definition
            .operation
    };
    let FeatureOperation::Primitive(value) = operation("#Box") else {
        panic!("box")
    };
    let PrimitiveShape::Box { size } = &value.shape else {
        panic!("box dimensions")
    };
    for (amount, expected) in size.iter().zip([10.0, 20.0, 30.0]) {
        let actual = match amount {
            Some(Dimension::Literal(value)) => value.get(),
            Some(Dimension::Parameter(id)) => match ir
                .design
                .parameters
                .iter()
                .find(|p| p.id == *id)
                .unwrap()
                .value
            {
                Some(cadmpeg_ir::design::parameter::ParameterValue::Number(value)) => value.get(),
                _ => panic!("missing size"),
            },
            Some(Dimension::Negated(_)) | None => panic!("no positive size"),
        };
        assert_eq!(actual, expected);
    }
    let FeatureOperation::Loft(value) = operation("#Loft") else {
        panic!("loft")
    };
    assert_eq!(value.sections.len(), 2);
    for (section, suffix) in value.sections.iter().zip(["#S1", "#S2"]) {
        let SectionForm::Profile(selection) = &section.form else {
            panic!("section")
        };
        assert!(
            matches!(&selection.picks, Picks::Named(picks) if matches!(&picks.as_slice()[0].target, PickTarget::Sketch(id) if id.as_str().ends_with(suffix)))
        );
    }
    assert!(matches!(value.shape.ruled, Some(Dimension::Literal(true))));
    let Some(Dimension::Parameter(degree)) = &value.shape.max_degree else {
        panic!("max degree")
    };
    assert!(matches!(
        ir.design
            .parameters
            .iter()
            .find(|p| p.id == *degree)
            .unwrap()
            .value,
        Some(cadmpeg_ir::design::parameter::ParameterValue::Integer(7))
    ));
    let (written, _) = cadir_round_trip(&ir);
    assert_eq!(written.design.features, ir.design.features);
}

#[test]
fn part_extrusion_states_both_lengths() {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::ops::shared::{Limit, Span};

    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2"><Object type="Sketcher::SketchObject" name="Sketch"/><Object type="Part::Extrusion" name="Extrusion"/></Objects>
<ObjectData Count="2"><Object name="Sketch"><Properties Count="0"/></Object>
<Object name="Extrusion"><Properties Count="9">
<Property name="Base" type="App::PropertyLink"><Link value="Sketch"/></Property>
<Property name="Dir" type="App::PropertyVector"><PropertyVector valueX="0" valueY="0" valueZ="1"/></Property>
<Property name="LengthFwd" type="App::PropertyLength"><Float value="6"/></Property>
<Property name="LengthRev" type="App::PropertyLength"><Float value="2"/></Property>
<Property name="Solid" type="App::PropertyBool"><Bool value="true"/></Property>
<Property name="TaperAngle" type="App::PropertyAngle"><Float value="5"/></Property>
<Property name="TaperAngleRev" type="App::PropertyAngle"><Float value="3"/></Property>
<Property name="InnerWireTaper" type="App::PropertyEnumeration"><Integer value="0"/></Property>
<Property name="FaceMakerClass" type="App::PropertyString"><String value="Part::FaceMakerUnified"/></Property>
</Properties></Object></ObjectData></Document>"#;
    let ir = decode(&archive(document), DecodeDepth::Design);
    let operation = &ir
        .design
        .features
        .iter()
        .find(|f| f.id.as_str().ends_with("#Extrusion"))
        .unwrap()
        .definition
        .operation;
    let FeatureOperation::Extrude(value) = operation else {
        panic!("{operation:?}")
    };
    let Some(Span::Between { start, end }) = &value.span else {
        panic!("{:?}", value.span)
    };
    assert!(matches!(
        value.draft.as_ref().and_then(|d| d.holes.as_ref()),
        Some(cadmpeg_ir::design::ops::swept::HoleDraft::WithRegion)
    ));
    assert!(value
        .native_options
        .contains_key(&cadmpeg_ir::codec_name!("fcstd:FaceMakerClass")));
    for (class, expected) in [
        (
            "Part::FaceMakerSimple",
            cadmpeg_ir::design::options::LoopNesting::Independent,
        ),
        (
            "Part::FaceMakerCheese",
            cadmpeg_ir::design::options::LoopNesting::OneLevel,
        ),
        (
            "Part::FaceMakerExtrusion",
            cadmpeg_ir::design::options::LoopNesting::OneLevel,
        ),
        (
            "Part::FaceMakerBullseye",
            cadmpeg_ir::design::options::LoopNesting::Alternate,
        ),
        (
            "Part::FaceMakerRing",
            cadmpeg_ir::design::options::LoopNesting::EveryLevel,
        ),
    ] {
        let modified = document.replace("Part::FaceMakerUnified", class);
        let decoded = decode(&archive(&modified), DecodeDepth::Design);
        let operation = &decoded
            .design
            .features
            .iter()
            .find(|f| f.id.as_str().ends_with("#Extrusion"))
            .unwrap()
            .definition
            .operation;
        let FeatureOperation::Extrude(extrude) = operation else {
            panic!("extrude")
        };
        assert_eq!(extrude.loops, Some(expected));
        assert!(!extrude
            .native_options
            .contains_key(&cadmpeg_ir::codec_name!("fcstd:FaceMakerClass")));
    }
    for (limit, expected) in [(start.as_ref(), 2.0), (end.as_ref(), 6.0)] {
        let Limit::Amount(amount) = limit else {
            panic!("{limit:?}")
        };
        let number = match amount {
            Dimension::Literal(value) => value.get(),
            Dimension::Parameter(id) => match ir
                .design
                .parameters
                .iter()
                .find(|p| p.id == *id)
                .unwrap()
                .value
            {
                Some(cadmpeg_ir::design::parameter::ParameterValue::Number(value)) => value.get(),
                _ => panic!("missing length"),
            },
            Dimension::Negated(_) => panic!("{amount:?}"),
        };
        assert_eq!(number, expected);
    }
    let (written, _) = cadir_round_trip(&ir);
    assert_eq!(written.design.features, ir.design.features);
}

type PartExtent = (f64, [Option<f64>; 2], [Option<f64>; 2]);

fn part_extent(lengths: [f64; 2], tapers: [f64; 2], symmetric: bool) -> Option<PartExtent> {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::ops::shared::{Limit, Span};
    use cadmpeg_ir::design::ops::swept::ExtrudeDirection;
    use cadmpeg_ir::design::parameter::ParameterValue;

    let document = format!(
        r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2"><Object type="Sketcher::SketchObject" name="Sketch"/><Object type="Part::Extrusion" name="Extrusion"/></Objects>
<ObjectData Count="2"><Object name="Sketch"><Properties Count="0"/></Object>
<Object name="Extrusion"><Properties Count="7">
<Property name="Base" type="App::PropertyLink"><Link value="Sketch"/></Property>
<Property name="Dir" type="App::PropertyVector"><PropertyVector valueX="0" valueY="0" valueZ="7"/></Property>
<Property name="LengthFwd" type="App::PropertyDistance"><Float value="{}"/></Property>
<Property name="LengthRev" type="App::PropertyDistance"><Float value="{}"/></Property>
<Property name="Symmetric" type="App::PropertyBool"><Bool value="{symmetric}"/></Property>
<Property name="TaperAngle" type="App::PropertyAngle"><Float value="{}"/></Property>
<Property name="TaperAngleRev" type="App::PropertyAngle"><Float value="{}"/></Property>
</Properties></Object></ObjectData></Document>"#,
        lengths[0], lengths[1], tapers[0], tapers[1]
    );
    let ir = decode(&archive(&document), DecodeDepth::Design);
    let operation = &ir
        .design
        .features
        .iter()
        .find(|f| f.id.as_str().ends_with("#Extrusion"))
        .unwrap()
        .definition
        .operation;
    let FeatureOperation::Extrude(extrude) = operation else {
        return None;
    };
    let number = |id: &cadmpeg_ir::design::ids::ParameterId| match ir
        .design
        .parameters
        .iter()
        .find(|p| p.id == *id)
        .unwrap()
        .value
    {
        Some(ParameterValue::Number(value)) => value.get(),
        _ => panic!("{id:?} has no number"),
    };
    let amount = |limit: &Limit<cadmpeg_ir::scalar::Length>| match limit {
        Limit::AtOrigin => None,
        Limit::Amount(Dimension::Literal(value)) => Some(value.get()),
        Limit::Amount(Dimension::Parameter(id)) => Some(number(id)),
        Limit::Amount(Dimension::Negated(id)) => Some(-number(id)),
        limit => panic!("{limit:?}"),
    };
    let taper = |angle: &Option<Dimension<cadmpeg_ir::scalar::Angle>>| {
        angle.as_ref().map(|angle| {
            let radians = match angle {
                Dimension::Literal(value) => value.get(),
                Dimension::Parameter(id) => number(id),
                Dimension::Negated(id) => -number(id),
            };
            radians.to_degrees().round()
        })
    };
    let Some(ExtrudeDirection::Along { direction, .. }) = &extrude.direction else {
        panic!("{:?}", extrude.direction)
    };
    let limits = match extrude.span.as_ref().unwrap() {
        Span::Between { start, end } => [amount(start), amount(end)],
        Span::Symmetric { amount: total, .. } => {
            let half = amount(&Limit::Amount(total.clone().unwrap())).unwrap() / 2.0;
            [Some(half), Some(half)]
        }
    };
    let draft = extrude.draft.as_ref();
    let mut tapers = [
        draft.and_then(|draft| taper(&draft.start)),
        draft.and_then(|draft| taper(&draft.end)),
    ];
    if matches!(extrude.span, Some(Span::Symmetric { .. })) {
        assert!(tapers[0].is_none());
        tapers[0] = tapers[1];
    }
    Some((
        direction.resolved.as_ref().unwrap().as_raw().z,
        limits,
        tapers,
    ))
}

#[test]
fn a_part_extrusion_runs_between_its_signed_lengths() {
    let none = [None, None];
    for (lengths, tapers, symmetric, expected) in [
        (
            [6.0, 2.0],
            [0.0; 2],
            false,
            Some((1.0, [Some(2.0), Some(6.0)], none)),
        ),
        (
            [10.0, -4.0],
            [0.0; 2],
            false,
            Some((1.0, [Some(-4.0), Some(10.0)], none)),
        ),
        (
            [-4.0, 10.0],
            [0.0; 2],
            false,
            Some((1.0, [Some(10.0), Some(-4.0)], none)),
        ),
        (
            [4.0, -10.0],
            [0.0; 2],
            false,
            Some((-1.0, [Some(10.0), Some(-4.0)], none)),
        ),
        (
            [-10.0, 4.0],
            [0.0; 2],
            false,
            Some((-1.0, [Some(-4.0), Some(10.0)], none)),
        ),
        (
            [-6.0, -2.0],
            [5.0, 3.0],
            false,
            Some((-1.0, [Some(2.0), Some(6.0)], [Some(3.0), Some(5.0)])),
        ),
        (
            [-6.0, 0.0],
            [5.0, 0.0],
            false,
            Some((-1.0, [None, Some(6.0)], [None, Some(5.0)])),
        ),
        (
            [0.0, 6.0],
            [0.0, 5.0],
            false,
            Some((-1.0, [None, Some(6.0)], [None, Some(-5.0)])),
        ),
        (
            [0.0, -6.0],
            [0.0, 5.0],
            false,
            Some((1.0, [None, Some(6.0)], [None, Some(5.0)])),
        ),
        (
            [0.0, 0.0],
            [0.0; 2],
            false,
            Some((1.0, [None, Some(7.0)], none)),
        ),
        ([5.0, -5.0], [0.0; 2], false, None),
        ([10.0, -4.0], [5.0, 5.0], false, None),
        (
            [6.0, 2.0],
            [5.0, 5.0],
            true,
            Some((1.0, [Some(3.0), Some(3.0)], [Some(-5.0), Some(-5.0)])),
        ),
        (
            [6.0, 2.0],
            [5.0, 0.0],
            true,
            Some((1.0, [Some(3.0), Some(3.0)], [None, Some(-5.0)])),
        ),
        (
            [-6.0, 0.0],
            [5.0, 5.0],
            true,
            Some((-1.0, [Some(3.0), Some(3.0)], [Some(5.0), Some(5.0)])),
        ),
    ] {
        assert_eq!(
            part_extent(lengths, tapers, symmetric),
            expected,
            "{lengths:?} {tapers:?} {symmetric}"
        );
    }
}

#[test]
fn two_sided_pad_binds_each_positive_extent() {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::ops::shared::{Limit, Span};
    use cadmpeg_ir::design::parameter::ParameterValue;

    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2"><Object type="Sketcher::SketchObject" name="Sketch"/><Object type="PartDesign::Pad" name="Pad"/></Objects>
<ObjectData Count="2"><Object name="Sketch"><Properties Count="0"/></Object>
<Object name="Pad"><Properties Count="9">
<Property name="Profile" type="App::PropertyLink"><Link value="Sketch"/></Property>
<Property name="SideType" type="App::PropertyEnumeration"><Integer value="1"/></Property>
<Property name="Length" type="App::PropertyLength"><Float value="6"/></Property>
<Property name="Length2" type="App::PropertyLength"><Float value="2"/></Property>
<Property name="UseCustomVector" type="App::PropertyBool"><Bool value="true"/></Property>
<Property name="Direction" type="App::PropertyVector"><PropertyVector valueX="0" valueY="0" valueZ="1"/></Property>
<Property name="Type2" type="App::PropertyEnumeration"><Integer value="0"/></Property>
<Property name="TaperAngle" type="App::PropertyAngle"><Float value="5"/></Property>
<Property name="TaperAngle2" type="App::PropertyAngle"><Float value="3"/></Property>
</Properties></Object></ObjectData></Document>"#;
    let ir = decode(&archive(document), DecodeDepth::Design);
    let operation = &ir
        .design
        .features
        .iter()
        .find(|feature| feature.id.as_str() == "fcstd:design:feature#Pad")
        .unwrap()
        .definition
        .operation;
    let FeatureOperation::Extrude(value) = operation else {
        panic!("{operation:?}");
    };
    let Some(Span::Between { start, end }) = &value.span else {
        panic!("{:?}", value.span);
    };
    for (limit, name, expected) in [
        (start.as_ref(), "Length2", 2.0),
        (end.as_ref(), "Length", 6.0),
    ] {
        let Limit::Amount(Dimension::Parameter(id)) = limit else {
            panic!("{limit:?}");
        };
        let parameter = ir.design.parameters.iter().find(|p| p.id == *id).unwrap();
        assert_eq!(
            parameter
                .name
                .as_ref()
                .map(cadmpeg_core::text::NonBlankString::as_str),
            Some(name)
        );
        assert!(
            matches!(parameter.value, Some(ParameterValue::Number(value)) if value.get() == expected)
        );
    }
    let draft = value.draft.as_ref().expect("two-sided draft");
    for (angle, name) in [(&draft.end, "TaperAngle"), (&draft.start, "TaperAngle2")] {
        let Some(Dimension::Negated(id)) = angle else {
            panic!("{angle:?}");
        };
        let parameter = ir.design.parameters.iter().find(|p| p.id == *id).unwrap();
        assert_eq!(
            parameter
                .name
                .as_ref()
                .map(cadmpeg_core::text::NonBlankString::as_str),
            Some(name)
        );
    }
}

#[test]
fn revolution_keeps_axis_and_two_bound_angles() {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::ops::shared::{Limit, Span};
    use cadmpeg_ir::design::parameter::ParameterValue;

    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2"><Object type="Sketcher::SketchObject" name="Sketch"/><Object type="PartDesign::Revolution" name="Sweep"/></Objects>
<ObjectData Count="2"><Object name="Sketch"><Properties Count="0"/></Object>
<Object name="Sweep"><Properties Count="6">
<Property name="Profile" type="App::PropertyLink"><Link value="Sketch"/></Property>
<Property name="Base" type="App::PropertyVector"><PropertyVector valueX="1" valueY="2" valueZ="3"/></Property>
<Property name="Axis" type="App::PropertyVector"><PropertyVector valueX="0" valueY="0" valueZ="2"/></Property>
<Property name="Type" type="App::PropertyEnumeration"><Integer value="4"/></Property>
<Property name="Angle" type="App::PropertyAngle"><Float value="90"/></Property>
<Property name="Angle2" type="App::PropertyAngle"><Float value="45"/></Property>
</Properties></Object></ObjectData></Document>"#;
    for (class, expected) in [
        (
            "Part::FaceMakerSimple",
            Some(cadmpeg_ir::design::options::LoopNesting::Independent),
        ),
        (
            "Part::FaceMakerCheese",
            Some(cadmpeg_ir::design::options::LoopNesting::OneLevel),
        ),
        (
            "Part::FaceMakerExtrusion",
            Some(cadmpeg_ir::design::options::LoopNesting::OneLevel),
        ),
        (
            "Part::FaceMakerBullseye",
            Some(cadmpeg_ir::design::options::LoopNesting::Alternate),
        ),
        (
            "Part::FaceMakerRing",
            Some(cadmpeg_ir::design::options::LoopNesting::EveryLevel),
        ),
        ("Part::FaceMakerUnified", None),
    ] {
        let part = document.replace("PartDesign::Revolution", "Part::Revolution").replace("<Object name=\"Sweep\"><Properties Count=\"6\">", &format!("<Object name=\"Sweep\"><Properties Count=\"7\"><Property name=\"FaceMakerClass\" type=\"App::PropertyString\"><String value=\"{class}\"/></Property>"));
        let decoded = decode(&archive(&part), DecodeDepth::Design);
        let feature = decoded
            .design
            .features
            .iter()
            .find(|f| f.id.as_str().ends_with("#Sweep"))
            .unwrap();
        let FeatureOperation::Revolve(revolve) = &feature.definition.operation else {
            panic!("revolve")
        };
        assert_eq!(revolve.loops, expected);
        assert_eq!(
            revolve
                .native_options
                .contains_key(&cadmpeg_ir::codec_name!("fcstd:FaceMakerClass")),
            expected.is_none()
        );
    }
    let ir = decode(&archive(document), DecodeDepth::Design);
    let feature = ir
        .design
        .features
        .iter()
        .find(|f| f.id.as_str() == "fcstd:design:feature#Sweep")
        .unwrap();
    let FeatureOperation::Revolve(value) = &feature.definition.operation else {
        panic!("{:?}", feature.definition.operation);
    };
    let axis = value
        .axis
        .as_ref()
        .and_then(|axis| axis.resolved.as_ref())
        .unwrap();
    assert_eq!(
        axis.origin.get(),
        cadmpeg_ir::math::Point3::new(1.0, 2.0, 3.0)
    );
    assert_eq!(cadmpeg_ir::math::Vector3::from(axis.direction).z, 1.0);
    let Some(Span::Between { start, end }) = &value.span else {
        panic!("{:?}", value.span);
    };
    for (limit, name, degrees) in [
        (start.as_ref(), "Angle2", 45.0_f64),
        (end.as_ref(), "Angle", 90.0_f64),
    ] {
        let Limit::Amount(Dimension::Parameter(id)) = limit else {
            panic!("{limit:?}");
        };
        let parameter = ir.design.parameters.iter().find(|p| p.id == *id).unwrap();
        assert_eq!(
            parameter
                .name
                .as_ref()
                .map(cadmpeg_core::text::NonBlankString::as_str),
            Some(name)
        );
        assert!(
            matches!(parameter.value, Some(ParameterValue::Number(v)) if (v.get() - degrees.to_radians()).abs() < EPS_ANGLE)
        );
    }
}

#[test]
fn part_revolution_float_angle_binds_as_an_angle() {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::ops::shared::Span;
    use cadmpeg_ir::design::parameter::ParameterValue;
    use cadmpeg_ir::design::units::{Quantity, ValueKind};
    let ir = decode(CORE_OPERATIONS, DecodeDepth::Design);
    let feature = ir
        .design
        .features
        .iter()
        .find(|f| f.id.as_str() == "fcstd:design:feature#Revolution")
        .unwrap();
    let FeatureOperation::Revolve(value) = &feature.definition.operation else {
        panic!("{:?}", feature.definition.operation);
    };
    let Some(Span::Symmetric {
        amount: Some(Dimension::Parameter(id)),
        ..
    }) = &value.span
    else {
        panic!("{:?}", value.span);
    };
    let parameter = ir.design.parameters.iter().find(|p| p.id == *id).unwrap();
    assert_eq!(parameter.kind, Some(ValueKind::Quantity(Quantity::ANGLE)));
    assert!(
        matches!(parameter.value, Some(ParameterValue::Number(v)) if (v.get() - 225.0_f64.to_radians()).abs() < EPS_ANGLE)
    );
    let definition = json::to_value(&parameter.definition).unwrap();
    assert_eq!(definition["value"]["value"]["text"], "225[deg]");
}

#[test]
fn compound_keeps_ordered_distinct_links_as_tools() {
    use cadmpeg_ir::design::ops::shared::ToolDisposition;
    use cadmpeg_ir::design::options::BooleanOp;
    use cadmpeg_ir::design::selection::{PickTarget, Picks};
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="3"><Object type="Part::Box" name="A"/><Object type="Part::Box" name="B"/><Object type="Part::Compound" name="Compound"/></Objects>
<ObjectData Count="3"><Object name="A"><Properties Count="0"/></Object><Object name="B"><Properties Count="0"/></Object>
<Object name="Compound"><Properties Count="1"><Property name="Links" type="App::PropertyLinkList"><LinkList count="3"><Link value="B"/><Link value="A"/><Link value="B"/></LinkList></Property></Properties></Object></ObjectData></Document>"#;
    let ir = decode(&archive(document), DecodeDepth::Design);
    let feature = ir
        .design
        .features
        .iter()
        .find(|f| f.id.as_str() == "fcstd:design:feature#Compound")
        .unwrap();
    let FeatureOperation::Combine(value) = &feature.definition.operation else {
        panic!("{:?}", feature.definition.operation);
    };
    assert!(value.target.is_none());
    assert!(matches!(value.op, Some(BooleanOp::Compound)));
    assert!(matches!(value.tools_after, Some(ToolDisposition::Kept)));
    let Picks::Named(picks) = &value.tools.picks else {
        panic!("{:?}", value.tools);
    };
    assert!(
        matches!(picks.as_slice(), [a, b] if matches!(&a.target, PickTarget::FeatureResult(id) if id.as_str().ends_with("#B")) && matches!(&b.target, PickTarget::FeatureResult(id) if id.as_str().ends_with("#A")))
    );
}

#[test]
fn legacy_draft_array_projects_bound_dynamic_scalar_as_scope_parameter() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2">
 <Object type="Part::Feature" name="Seed"/>
 <Object type="Part::FeaturePython" name="Array"/>
</Objects>
<ObjectData Count="2">
 <Object name="Seed"><Properties Count="1">
  <Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property>
 </Properties></Object>
 <Object name="Array"><Properties Count="6">
  <Property name="Proxy" type="App::PropertyPythonObject"><Python value="IkFycmF5Ig==" encoded="yes" module="Draft" class="_Array"/></Property>
  <Property name="ArrayType" type="App::PropertyEnumeration" group="Draft" doc="" attr="0" ro="0" hide="0"><Integer value="0" CustomEnum="true"/><CustomEnumList count="2"><Enum value="ortho"/><Enum value="polar"/></CustomEnumList></Property>
  <Property name="Base" type="App::PropertyLink" group="Draft" doc="" attr="0" ro="0" hide="0"><Link value="Seed"/></Property>
  <Property name="NumberZ" type="App::PropertyInteger" group="Draft" doc="" attr="0" ro="0" hide="0"><Integer value="4"/></Property>
  <Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property>
  <Property name="ExpressionEngine" type="App::PropertyExpressionEngine"><ExpressionEngine count="1"><Expression path="NumberZ" expression="2 + 2"/></ExpressionEngine></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let decoded =
        crate::test_support::test_archive::decode_entries(&[("Document.xml", document.as_bytes())])
            .unwrap();
    let ir = decoded.ir();
    crate::test_support::test_archive::assert_valid_document(ir);
    assert!(
        decoded
            .report()
            .losses
            .iter()
            .all(|loss| loss.code.local_code() != "parameter.binding-unheld"),
        "{:?}",
        decoded.report().losses
    );
    let param = ir
        .design
        .parameters
        .iter()
        .find(|p| p.id.as_str() == "fcstd:design:parameter#Array:NumberZ")
        .unwrap();
    assert!(param.owner.is_none());
    assert_eq!(
        param
            .name
            .as_ref()
            .map(cadmpeg_core::text::NonBlankString::as_str),
        Some("Array.NumberZ")
    );
}

#[test]
fn legacy_draft_array_with_shape_projects_polar_and_ortho_patterns_and_boolean_operand() {
    use cadmpeg_ir::design::dimension::Dimension;

    let edge_brep = "CASCADE Topology V1, (c) Matra-Datavision
Locations 0
Curve2ds 0
Curves 1
1 0 0 0 1 0 0
Polygon3D 0
PolygonOnTriangulations 0
Surfaces 0
Triangulations 0
TShapes 3
Ve 0.001 0 0 0 0 0 1001000 *
Ve 0.001 10 0 0 0 0 1001000 *
Ed 0.001 1 1 0 1 1 0 0 10 0 1001000 +3 0 -2 0 *
+1 0 *";
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="6">
 <Object type="Spreadsheet::Sheet" name="Sheet"/>
 <Object type="Part::Cone" name="Cone"/>
 <Object type="Part::Cylinder" name="Cyl"/>
 <Object type="Part::FeaturePython" name="PolarArray"/>
 <Object type="Part::MultiFuse" name="Fusion"/>
 <Object type="Part::FeaturePython" name="OrthoArray"/>
</Objects>
<ObjectData Count="6">
 <Object name="Sheet"><Properties Count="1">
  <Property name="cells" type="Spreadsheet::PropertySheet"><Cells Count="1"><Cell address="A1" content="5"/></Cells></Property>
 </Properties></Object>
 <Object name="Cone"><Properties Count="4">
  <Property name="Radius1" type="App::PropertyLength"><Float value="2"/></Property>
  <Property name="Radius2" type="App::PropertyLength"><Float value="1"/></Property>
  <Property name="Height" type="App::PropertyLength"><Float value="5"/></Property>
  <Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property>
 </Properties></Object>
 <Object name="Cyl"><Properties Count="3">
  <Property name="Radius" type="App::PropertyLength"><Float value="3"/></Property>
  <Property name="Height" type="App::PropertyLength"><Float value="10"/></Property>
  <Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property>
 </Properties></Object>
 <Object name="PolarArray"><Properties Count="9">
  <Property name="Proxy" type="App::PropertyPythonObject"><Python value="IkFycmF5Ig==" encoded="yes" module="Draft" class="_Array"/></Property>
  <Property name="ArrayType" type="App::PropertyEnumeration" group="Draft" doc="" attr="0" ro="0" hide="0"><Integer value="1"/></Property>
  <Property name="Base" type="App::PropertyLink" group="Draft" doc="" attr="0" ro="0" hide="0"><Link value="Cone"/></Property>
  <Property name="NumberPolar" type="App::PropertyInteger" group="Draft" doc="" attr="0" ro="0" hide="0"><Integer value="4"/></Property>
  <Property name="Angle" type="App::PropertyAngle" group="Draft" doc="" attr="0" ro="0" hide="0"><Float value="360"/></Property>
  <Property name="Axis" type="App::PropertyVector" group="Draft" doc="" attr="0" ro="0" hide="0"><PropertyVector valueX="0" valueY="0" valueZ="1"/></Property>
  <Property name="Center" type="App::PropertyVector" group="Draft" doc="" attr="0" ro="0" hide="0"><PropertyVector valueX="0" valueY="0" valueZ="0"/></Property>
  <Property name="Fuse" type="App::PropertyBool" group="Draft" doc="" attr="0" ro="0" hide="0"><Bool value="false"/></Property>
  <Property name="Shape" type="Part::PropertyPartShape"><Part file="Polar.brp"/></Property>
 </Properties></Object>
 <Object name="Fusion"><Properties Count="2">
  <Property name="Shapes" type="App::PropertyLinkList"><LinkList count="2"><Link value="Cyl"/><Link value="PolarArray"/></LinkList></Property>
  <Property name="Shape" type="Part::PropertyPartShape"><Part file="Fusion.brp"/></Property>
 </Properties></Object>
 <Object name="OrthoArray"><Properties Count="11">
  <Property name="Proxy" type="App::PropertyPythonObject"><Python value="IkFycmF5Ig==" encoded="yes" module="Draft" class="_Array"/></Property>
  <Property name="ArrayType" type="App::PropertyEnumeration" group="Draft" doc="" attr="0" ro="0" hide="0"><Integer value="0"/></Property>
  <Property name="Base" type="App::PropertyLink" group="Draft" doc="" attr="0" ro="0" hide="0"><Link value="Cone"/></Property>
  <Property name="NumberX" type="App::PropertyInteger" group="Draft" doc="" attr="0" ro="0" hide="0"><Integer value="1"/></Property>
  <Property name="NumberY" type="App::PropertyInteger" group="Draft" doc="" attr="0" ro="0" hide="0"><Integer value="1"/></Property>
  <Property name="NumberZ" type="App::PropertyInteger" group="Draft" doc="" attr="0" ro="0" hide="0"><Integer value="5"/></Property>
  <Property name="IntervalX" type="App::PropertyVectorDistance" group="Draft" doc="" attr="0" ro="0" hide="0"><PropertyVector valueX="1" valueY="0" valueZ="0"/></Property>
  <Property name="IntervalY" type="App::PropertyVectorDistance" group="Draft" doc="" attr="0" ro="0" hide="0"><PropertyVector valueX="0" valueY="1" valueZ="0"/></Property>
  <Property name="IntervalZ" type="App::PropertyVectorDistance" group="Draft" doc="" attr="0" ro="0" hide="0"><PropertyVector valueX="0" valueY="0" valueZ="-28"/></Property>
  <Property name="ExpressionEngine" type="App::PropertyExpressionEngine"><ExpressionEngine count="1"><Expression path="NumberZ" expression="Sheet.A1"/></ExpressionEngine></Property>
  <Property name="Shape" type="Part::PropertyPartShape"><Part file="Ortho.brp"/></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let decoded = crate::test_support::test_archive::decode_entries(&[
        ("Document.xml", document.as_bytes()),
        ("Polar.brp", edge_brep.as_bytes()),
        ("Fusion.brp", edge_brep.as_bytes()),
        ("Ortho.brp", edge_brep.as_bytes()),
    ])
    .unwrap();
    let ir = decoded.ir();
    crate::test_support::test_archive::assert_valid_document(ir);
    assert!(
        decoded
            .report()
            .losses
            .iter()
            .all(|loss| loss.code.local_code() != "feature.operand-not-transferred"),
        "{:?}",
        decoded.report().losses
    );
    let feature = |name: &str| {
        ir.design
            .features
            .iter()
            .find(|f| f.id.as_str() == format!("fcstd:design:feature#{name}"))
            .unwrap()
    };
    let FeatureOperation::Pattern(polar) = &feature("PolarArray").definition.operation else {
        panic!("{:?}", feature("PolarArray").definition.operation);
    };
    assert!(matches!(
        polar.seeds,
        cadmpeg_ir::design::ops::body::PatternSeeds::Bodies {
            join: Some(false),
            ..
        }
    ));
    assert!(matches!(
        polar.layout,
        cadmpeg_ir::design::ops::shared::PatternLayout::Circular(ref c)
            if matches!(
                c.angular.spacing,
                cadmpeg_ir::design::ops::shared::Spacing::Fit {
                    count: Some(Dimension::Literal(4))
                }
            )
    ));
    let FeatureOperation::Pattern(ortho) = &feature("OrthoArray").definition.operation else {
        panic!("{:?}", feature("OrthoArray").definition.operation);
    };
    assert!(matches!(
        ortho.layout,
        cadmpeg_ir::design::ops::shared::PatternLayout::Linear(ref l)
            if matches!(
                &l.first.run.spacing,
                cadmpeg_ir::design::ops::shared::Spacing::Pitch {
                    count: Some(Dimension::Parameter(id)),
                    pitch: Some(Dimension::Literal(p)),
                } if id.as_str() == "fcstd:design:parameter#OrthoArray:NumberZ"
                    && (p.get() - 28.0).abs() < 1e-9
            )
    ));
}
