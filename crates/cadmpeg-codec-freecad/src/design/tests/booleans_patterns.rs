// SPDX-License-Identifier: Apache-2.0
//! Design booleans-patterns transfer unit tests.

use crate::test_support::feature_of;
use crate::test_support::test_archive::{
    archive, archive_entries, assert_valid_document, decode_document,
};
use crate::{test_support::non_placement_losses, FcstdCodec};
use cadmpeg_ir::{Codec, DecodeOptions};
use std::io::Cursor;

const EPS_PATTERN_ANGLE: f64 = 1.0e-12;

#[track_caller]
fn assert_combine(
    ir: &cadmpeg_ir::CadIr,
    name: &str,
    op: cadmpeg_ir::design::options::BooleanOp,
    target: Option<&str>,
    tools: &[&str],
) {
    use cadmpeg_ir::design::feature::FeatureOperation as Operation;
    use cadmpeg_ir::design::selection::{PickTarget, Picks};
    let feature = |name: &str| feature_of(ir, name);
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
        assert!(matches!(&pick.target, PickTarget::FeatureResult(id) if id == &feature(name).id));
    }
}

#[test]
fn transfers_ordered_part_boolean_operands_and_infers_dependencies() {
    use cadmpeg_ir::design::options::BooleanOp;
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
    let result = decode_document(document).expect("Part booleans");
    for (name, op, target, tools) in [
        ("Cut", BooleanOp::Cut, Some("A"), vec!["B"]),
        ("Fuse", BooleanOp::Join, None, vec!["Cut", "C"]),
    ] {
        assert_combine(result.ir(), name, op, target, &tools);
    }
    assert!(non_placement_losses(result.report()).is_empty());
}

#[test]
pub(crate) fn transfers_partdesign_boolean_base_and_group_rules() {
    use cadmpeg_ir::design::options::BooleanOp;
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
    let result = decode_document(document).expect("PartDesign booleans");
    for (name, op, target, tools) in [
        ("Fuse", BooleanOp::Join, "C", vec!["A", "B"]),
        ("Cut", BooleanOp::Cut, "A", vec!["B", "C"]),
    ] {
        assert_combine(result.ir(), name, op, Some(target), &tools);
    }
    assert!(non_placement_losses(result.report()).is_empty());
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
    let named = |id: &cadmpeg_ir::design::ids::ParameterId, name: &str| {
        let parameter = result
            .ir()
            .design
            .parameters
            .iter()
            .find(|parameter| &parameter.id == id)
            .expect("stage parameter");
        parameter.id.as_str() == format!("fcstd:design:parameter#{}", name.replace('.', ":"))
            && parameter
                .name
                .as_ref()
                .is_some_and(|stated| stated.as_str() == name)
            && parameter.owner
                == Some(cadmpeg_ir::design::parameter::ParameterOwner::Feature(
                    result
                        .ir()
                        .design
                        .features
                        .iter()
                        .find(|feature| crate::test_support::of_object(feature, "Multi"))
                        .expect("multi-transform")
                        .id
                        .clone(),
                ))
    };
    assert!(matches!(
        &linear.first.run.spacing,
        Spacing::Span {
            count: Some(Dimension::Parameter(count)),
            span: Some(Dimension::Parameter(span)),
        } if named(count, "Linear.Occurrences") && named(span, "Linear.Length")
    ));
    assert!(matches!(
        &scale.count,
        Some(Dimension::Parameter(count)) if named(count, "Scaled.Occurrences")
    ));
    assert!(matches!(
        &scale.factor,
        Some(Dimension::Parameter(factor)) if named(factor, "Scaled.Factor")
    ));
    let stage_loss = crate::loss::FreecadLossCode::ParameterStageNotTransferred
        .note("")
        .code;
    let losses = non_placement_losses(result.report());
    assert!(
        losses
            .iter()
            .all(|loss| loss.code != stage_loss && !loss.message.contains("composite stage")),
        "{losses:?}"
    );
}

const EPS_ORIGIN_AXIS: f64 = 1.0e-12;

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
        let cadmpeg_ir::design::ops::shared::Spacing::Span {
            count: Some(cadmpeg_ir::design::dimension::Dimension::Parameter(id)),
            ..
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

#[test]
fn pattern_implicit_predecessor_skips_sketch_and_picks_solid_feature() {
    use cadmpeg_ir::design::feature::FeatureOperation as Operation;
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="4">
 <Object type="PartDesign::Body" name="Body" id="1"/>
 <Object type="PartDesign::Pad" name="Pad" id="2"/>
 <Object type="Sketcher::SketchObject" name="Sketch" id="3"/>
 <Object type="PartDesign::PolarPattern" name="Polar" id="4"/>
</Objects>
<ObjectData Count="4">
 <Object name="Body"><Properties Count="2">
  <Property name="Group" type="App::PropertyLinkList"><LinkList count="3"><Link value="Pad"/><Link value="Sketch"/><Link value="Polar"/></LinkList></Property>
  <Property name="Tip" type="App::PropertyLink"><Link value="Polar"/></Property>
 </Properties></Object>
 <Object name="Sketch"><Properties Count="1">
  <Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property>
 </Properties></Object>
 <Object name="Pad"><Properties Count="2">
  <Property name="Profile" type="App::PropertyLink"><Link value="Sketch"/></Property>
  <Property name="Length" type="App::PropertyLength"><Float value="10"/></Property>
 </Properties></Object>
 <Object name="Polar"><Properties Count="4">
  <Property name="Axis" type="App::PropertyLinkSub"><LinkSub value="Sketch" count="1"><Sub value="N_Axis"/></LinkSub></Property>
  <Property name="Mode" type="App::PropertyEnumeration"><Integer value="0"/></Property>
  <Property name="Angle" type="App::PropertyAngle"><Float value="360"/></Property>
  <Property name="Occurrences" type="App::PropertyInteger"><Integer value="4"/></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("decodes");
    let polar = result
        .ir()
        .design
        .features
        .iter()
        .find(|feature| crate::test_support::of_object(feature, "Polar"))
        .expect("Polar");
    let Operation::Pattern(pattern) = &polar.definition.operation else {
        panic!("expected Pattern, got {:?}", polar.definition.operation);
    };
    let text = format!("{:?}", pattern.seeds);
    assert!(text.contains("#Pad"), "seed should be Pad, got {text}");
}

#[test]
fn legacy_polar_draft_array_with_interval_axis_stays_native() {
    use cadmpeg_ir::design::feature::FeatureOperation as Operation;
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2">
 <Object type="Part::Box" name="Box" id="1"/>
 <Object type="Part::FeaturePython" name="Array" id="2"/>
</Objects>
<ObjectData Count="2">
 <Object name="Box"><Properties Count="3">
  <Property name="Length" type="App::PropertyLength"><Float value="5"/></Property>
  <Property name="Width" type="App::PropertyLength"><Float value="5"/></Property>
  <Property name="Height" type="App::PropertyLength"><Float value="5"/></Property>
 </Properties></Object>
 <Object name="Array"><Properties Count="9">
  <Property name="Proxy" type="App::PropertyPythonObject"><Python value="bnVsbA==" encoded="yes" module="Draft" class="_Array"/></Property>
  <Property name="Base" type="App::PropertyLink"><Link value="Box"/></Property>
  <Property name="Shape" type="Part::PropertyPartShape"><Part file="Array.Shape.brp"/></Property>
  <Property name="ArrayType" type="App::PropertyEnumeration"><Integer value="1"/></Property>
  <Property name="NumberPolar" type="App::PropertyInteger"><Integer value="4"/></Property>
  <Property name="Angle" type="App::PropertyAngle"><Float value="360"/></Property>
  <Property name="Axis" type="App::PropertyVector"><PropertyVector valueX="0" valueY="0" valueZ="1"/></Property>
  <Property name="Center" type="App::PropertyVector"><PropertyVector valueX="0" valueY="0" valueZ="0"/></Property>
  <Property name="IntervalAxis" type="App::PropertyVector"><PropertyVector valueX="0" valueY="0" valueZ="5"/></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let result = crate::test_support::test_archive::decode_entries(&[
        ("Document.xml", document.as_bytes()),
        ("Array.Shape.brp", b"CASCADE Topology V1, (c) Matra-Datavision\nLocations 0\nCurve2ds 0\nCurves 0\nPolygon3D 0\nPolygonOnTriangulations 0\nSurfaces 0\nTriangulations 0\nTShapes 0\n*"),
    ])
    .expect("decodes");
    let array = result
        .ir()
        .design
        .features
        .iter()
        .find(|feature| crate::test_support::of_object(feature, "Array"))
        .expect("Array");
    assert!(
        matches!(array.definition.operation, Operation::Native { .. }),
        "array with IntervalAxis should stay native, got {:?}",
        array.definition.operation
    );
}

#[test]
fn legacy_ortho_draft_array_without_unused_intervals_stays_linear() {
    use cadmpeg_ir::design::feature::FeatureOperation as Operation;
    use cadmpeg_ir::design::ops::shared::PatternLayout;
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2">
 <Object type="Part::Box" name="Box" id="1"/>
 <Object type="Part::FeaturePython" name="Array" id="2"/>
</Objects>
<ObjectData Count="2">
 <Object name="Box"><Properties Count="3">
  <Property name="Length" type="App::PropertyLength"><Float value="5"/></Property>
  <Property name="Width" type="App::PropertyLength"><Float value="5"/></Property>
  <Property name="Height" type="App::PropertyLength"><Float value="5"/></Property>
 </Properties></Object>
 <Object name="Array"><Properties Count="8">
  <Property name="Proxy" type="App::PropertyPythonObject"><Python value="bnVsbA==" encoded="yes" module="Draft" class="_Array"/></Property>
  <Property name="Base" type="App::PropertyLink"><Link value="Box"/></Property>
  <Property name="Shape" type="Part::PropertyPartShape"><Part file="Array.Shape.brp"/></Property>
  <Property name="ArrayType" type="App::PropertyEnumeration"><Integer value="0"/></Property>
  <Property name="NumberX" type="App::PropertyInteger"><Integer value="2"/></Property>
  <Property name="NumberY" type="App::PropertyInteger"><Integer value="1"/></Property>
  <Property name="NumberZ" type="App::PropertyInteger"><Integer value="1"/></Property>
  <Property name="IntervalX" type="App::PropertyVector"><PropertyVector valueX="10" valueY="0" valueZ="0"/></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let result = crate::test_support::test_archive::decode_entries(&[
        ("Document.xml", document.as_bytes()),
        ("Array.Shape.brp", b"CASCADE Topology V1, (c) Matra-Datavision\nLocations 0\nCurve2ds 0\nCurves 0\nPolygon3D 0\nPolygonOnTriangulations 0\nSurfaces 0\nTriangulations 0\nTShapes 0\n*"),
    ])
    .expect("decodes");
    let array = result
        .ir()
        .design
        .features
        .iter()
        .find(|feature| crate::test_support::of_object(feature, "Array"))
        .expect("Array");
    let Operation::Pattern(pattern) = &array.definition.operation else {
        panic!(
            "expected linear Pattern, got {:?}",
            array.definition.operation
        );
    };
    assert!(
        matches!(pattern.layout, PatternLayout::Linear(_)),
        "expected Linear layout, got {:?}",
        pattern.layout
    );
}
