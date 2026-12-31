// SPDX-License-Identifier: Apache-2.0
//! Design primitives transfer unit tests.

const EPS_SCALAR_ROUND_TRIP: f64 = 1.0e-12;

use crate::test_support::native_arena;
use crate::test_support::test_archive::{
    archive, archive_entries, assert_valid_document, decode_document,
};
use crate::FcstdCodec;
use cadmpeg_ir::{Codec, DecodeOptions};
use std::io::Cursor;

const EPS_PARAMETER_VALUE: f64 = 1.0e-12;

#[test]
fn part_fillet_uses_the_stored_edge_index() {
    use crate::test_support::test_archive::{rewrite_entry, CORE_OPERATIONS};
    use cadmpeg_ir::design::feature::FeatureOperation as Operation;
    use cadmpeg_ir::design::ops::dressup::FilletSet;
    use cadmpeg_ir::design::refs::EntityRef;
    use cadmpeg_ir::design::selection::Picks;
    let selected = |indices: &[i32]| {
        let archive = rewrite_entry(CORE_OPERATIONS, "Edges", |_| {
            let mut bytes = Vec::new();
            bytes.extend_from_slice(&u32::try_from(indices.len()).unwrap().to_le_bytes());
            for index in indices {
                bytes.extend_from_slice(&index.to_le_bytes());
                bytes.extend_from_slice(&2.0_f64.to_le_bytes());
                bytes.extend_from_slice(&2.0_f64.to_le_bytes());
            }
            bytes
        });
        let decoded = FcstdCodec
            .decode(&mut Cursor::new(archive), &DecodeOptions::default())
            .unwrap();
        let feature = decoded
            .ir()
            .design
            .features
            .iter()
            .find(|feature| crate::test_support::of_object(feature, "PartFillet"))
            .unwrap();
        let Operation::Fillet(fillet) = &feature.definition.operation else {
            return None;
        };
        let [FilletSet::Edges { edges, .. }] = fillet.sets.as_slice() else {
            panic!("fillet set")
        };
        let Picks::Named(picks) = &edges.picks else {
            return None;
        };
        picks
            .as_slice()
            .iter()
            .map(|pick| match pick.resolved.as_deref() {
                Some([EntityRef::Edge(id)]) => Some(id.as_str().to_owned()),
                _ => None,
            })
            .collect::<Option<Vec<_>>>()
    };
    let first = selected(&[1]).expect("Edge1");
    let second = selected(&[2]).expect("Edge2");
    assert_eq!(first.len(), 1);
    assert_eq!(second.len(), 1);
    assert_ne!(first, second);
    assert_eq!(
        selected(&[2, 1]),
        Some(vec![second[0].clone(), first[0].clone()])
    );
    for invalid in [&[1, 1][..], &[0], &[-1], &[i32::MAX]] {
        assert!(selected(invalid).is_none());
    }
}

#[test]
fn part_fillet_and_chamfer_edge_values_admit_positive_lengths_once() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="3">
 <Object type="Part::Feature" name="Base" id="1"/>
 <Object type="Part::Fillet" name="Fillet" id="2"/>
 <Object type="Part::Chamfer" name="Chamfer" id="3"/>
</Objects>
<ObjectData Count="3">
 <Object name="Base"><Properties Count="0"/></Object>
 <Object name="Fillet"><Properties Count="2">
  <Property name="Base" type="App::PropertyLink"><Link value="Base"/></Property>
  <Property name="Edges" type="Part::PropertyFilletEdges"><FilletEdges file="FilletEdges"/></Property>
 </Properties></Object>
 <Object name="Chamfer"><Properties Count="2">
  <Property name="Base" type="App::PropertyLink"><Link value="Base"/></Property>
  <Property name="Edges" type="Part::PropertyFilletEdges"><FilletEdges file="ChamferEdges"/></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let edge_values = |first: f64, second: f64| {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&1_u32.to_le_bytes());
        bytes.extend_from_slice(&1_u32.to_le_bytes());
        bytes.extend_from_slice(&first.to_le_bytes());
        bytes.extend_from_slice(&second.to_le_bytes());
        bytes
    };
    for (first, second, constructed) in [(2.0, 3.0, true), (-1.0, 3.0, false)] {
        use cadmpeg_ir::design::feature::FeatureOperation as Operation;
        let fillet = edge_values(first, first);
        let chamfer = edge_values(first, second);
        let result = FcstdCodec
            .decode(
                &mut Cursor::new(archive_entries(&[
                    ("Document.xml", document.as_bytes()),
                    ("FilletEdges", &fillet),
                    ("ChamferEdges", &chamfer),
                ])),
                &DecodeOptions::default(),
            )
            .expect("Part dress-up entries");
        let operation = |name: &str| {
            &result
                .ir()
                .design
                .features
                .iter()
                .find(|feature| crate::test_support::of_object(feature, name))
                .unwrap()
                .definition
                .operation
        };
        assert_eq!(
            matches!(operation("Fillet"), Operation::Fillet(_)),
            constructed
        );
        assert_eq!(
            matches!(operation("Chamfer"), Operation::Chamfer(_)),
            constructed
        );
    }
}

#[test]
fn transfers_revolution_fillet_and_chamfer_semantics() {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::feature::FeatureOperation as Operation;
    use cadmpeg_ir::design::ops::dressup::{ChamferSize, FilletSet, FilletSize};
    use cadmpeg_ir::design::ops::shared::{Limit, Span};
    use cadmpeg_ir::design::options::NativeOption;
    use cadmpeg_ir::design::options::{Boolean, BooleanOp as DesignBoolean};
    use cadmpeg_ir::design::selection::{PickTarget, Picks};
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="6" Dependencies="1">
 <ObjectDeps Name="Sketch" Count="0"/>
 <ObjectDeps Name="Revolution" Count="1"><Dep Name="Sketch"/></ObjectDeps>
 <ObjectDeps Name="Fillet" Count="1"><Dep Name="Revolution"/></ObjectDeps>
 <ObjectDeps Name="Chamfer" Count="1"><Dep Name="Fillet"/></ObjectDeps>
 <ObjectDeps Name="LegacyChamfer" Count="1"><Dep Name="Chamfer"/></ObjectDeps>
 <ObjectDeps Name="Profileless" Count="0"/>
 <Object type="Sketcher::SketchObject" name="Sketch" id="1"/>
 <Object type="PartDesign::Revolution" name="Revolution" id="2"/>
 <Object type="PartDesign::Fillet" name="Fillet" id="3"/>
 <Object type="PartDesign::Chamfer" name="Chamfer" id="4"/>
 <Object type="PartDesign::Chamfer" name="LegacyChamfer" id="5"/>
 <Object type="PartDesign::Revolution" name="Profileless" id="6"/>
</Objects>
<ObjectData Count="6">
 <Object name="Sketch"><Properties Count="1"><Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="0"/></Property></Properties></Object>
 <Object name="Revolution"><Properties Count="5">
  <Property name="Profile" type="App::PropertyLink"><Link value="Sketch"/></Property>
 <Property name="Base" type="App::PropertyVector"><PropertyVector valueX="0" valueY="0" valueZ="0"/></Property>
 <Property name="Axis" type="App::PropertyVector"><PropertyVector valueX="0" valueY="1" valueZ="0"/></Property>
  <Property name="Type" type="App::PropertyEnumeration"><Integer value="0"/></Property>
  <Property name="Angle" type="App::PropertyAngle"><Float value="180"/></Property>
 </Properties></Object>
 <Object name="Fillet"><Properties Count="3">
  <Property name="Base" type="App::PropertyLinkSub"><LinkSub value="Revolution" count="1"><Sub value="Edge1"/></LinkSub></Property>
  <Property name="Radius" type="App::PropertyLength"><Float value="2"/></Property>
  <Property name="UseAllEdges" type="App::PropertyBool"><Bool value="true"/></Property>
 </Properties></Object>
 <Object name="Chamfer"><Properties Count="5">
  <Property name="Base" type="App::PropertyLinkSub"><LinkSub value="Fillet" count="1"><Sub value="Edge2"/></LinkSub></Property>
  <Property name="ChamferType" type="App::PropertyEnumeration"><Integer value="2"/></Property>
  <Property name="Size" type="App::PropertyLength"><Float value="1.5"/></Property>
  <Property name="Angle" type="App::PropertyAngle"><Float value="30"/></Property>
  <Property name="FlipDirection" type="App::PropertyBool"><Bool value="true"/></Property>
 </Properties></Object>
 <Object name="LegacyChamfer"><Properties Count="2">
  <Property name="Base" type="App::PropertyLinkSub"><LinkSub value="Chamfer" count="1"><Sub value="Edge3"/></LinkSub></Property>
  <Property name="Size" type="App::PropertyLength"><Float value="0.75"/></Property>
 </Properties></Object>
 <Object name="Profileless"><Properties Count="4">
  <Property name="Sketch" type="App::PropertyLink"><Link value=""/></Property>
  <Property name="Base" type="App::PropertyVector"><PropertyVector valueX="0" valueY="0" valueZ="0"/></Property>
  <Property name="Axis" type="App::PropertyVector"><PropertyVector valueX="0" valueY="0" valueZ="1"/></Property>
  <Property name="Angle" type="App::PropertyAngle"><Float value="360"/></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("core operations");
    let feature = |name: &str| {
        result
            .ir()
            .design
            .features
            .iter()
            .find(|feature| crate::test_support::of_object(feature, name))
            .unwrap()
    };
    let Operation::Revolve(revolution) = &feature("Revolution").definition.operation else {
        panic!("revolution")
    };
    assert!(
        matches!(&revolution.profile.picks, Picks::Named(picks) if matches!(picks.as_slice(), [pick] if matches!(&pick.target, PickTarget::Sketch(id) if id.as_str().ends_with("#Sketch"))))
    );
    assert!(
        matches!(&revolution.span, Some(Span::Between { end, .. }) if matches!(end.as_ref(), Limit::Amount(_)))
    );
    assert!(matches!(
        revolution.output.boolean,
        Some(Boolean::Apply {
            op: DesignBoolean::Join,
            ..
        })
    ));
    let Operation::Fillet(fillet) = &feature("Fillet").definition.operation else {
        panic!("fillet")
    };
    let [FilletSet::Edges { edges, section, .. }] = fillet.sets.as_slice() else {
        panic!("fillet set")
    };
    assert!(matches!(edges.picks, Picks::Rule { .. }));
    assert!(matches!(section.size, Some(FilletSize::Radius(_))));
    let Operation::Chamfer(chamfer) = &feature("Chamfer").definition.operation else {
        panic!("chamfer")
    };
    let [set] = chamfer.sets.as_slice() else {
        panic!("chamfer set")
    };
    assert!(matches!(set.size, Some(ChamferSize::DistanceAngle { .. })));
    assert_eq!(set.flip, None);
    assert_eq!(
        chamfer
            .native_options
            .get(&cadmpeg_ir::codec_name!("fcstd:FlipDirection")),
        Some(&NativeOption::Bool(Dimension::Literal(true)))
    );
    let Operation::Chamfer(chamfer) = &feature("LegacyChamfer").definition.operation else {
        panic!("legacy chamfer")
    };
    assert!(
        matches!(chamfer.sets.as_slice(), [set] if matches!(set.size, Some(ChamferSize::Distance(_))))
    );
    let Operation::Revolve(revolution) = &feature("Profileless").definition.operation else {
        panic!("profileless")
    };
    assert!(matches!(revolution.profile.picks, Picks::Unread));
    for (owner, name, expected) in [
        ("Revolution", "Angle", std::f64::consts::PI),
        ("Fillet", "Radius", 2.0),
        ("Chamfer", "Size", 1.5),
        ("Chamfer", "Angle", std::f64::consts::FRAC_PI_6),
        ("LegacyChamfer", "Size", 0.75),
    ] {
        assert!(result.ir().design.parameters.iter().any(|parameter| parameter.owner == Some(cadmpeg_ir::design::parameter::ParameterOwner::Feature(feature(owner).id.clone())) && parameter.name.as_ref().is_some_and(|actual| actual.as_str() == name) && matches!(&parameter.value, Some(cadmpeg_ir::design::parameter::ParameterValue::Number(value)) if (value.get() - expected).abs() < EPS_PARAMETER_VALUE)), "{owner}.{name}");
    }
}

#[test]
fn applies_legacy_partdesign_chamfer_flip_migration() {
    fn document(program_version: Option<&str>, chamfer_type: u32) -> String {
        let program_version = program_version.map_or(String::new(), |version| {
            format!(r#" ProgramVersion="{version}""#)
        });
        format!(
            r#"<Document SchemaVersion="4" FileVersion="1"{program_version}>
<Objects Count="2"><Object type="Part::Feature" name="Base"/><Object type="PartDesign::Chamfer" name="Chamfer"/></Objects>
<ObjectData Count="2"><Object name="Base"><Properties Count="0"/></Object>
<Object name="Chamfer"><Properties Count="7">
<Property name="Base" type="App::PropertyLinkSub"><LinkSub value="Base" count="1"><Sub value="Edge1"/></LinkSub></Property>
<Property name="ChamferType" type="App::PropertyEnumeration"><Integer value="{chamfer_type}"/></Property>
<Property name="Size" type="App::PropertyLength"><Float value="1.5"/></Property>
<Property name="Size2" type="App::PropertyLength"><Float value="2"/></Property>
<Property name="Angle" type="App::PropertyAngle"><Float value="30"/></Property>
<Property name="UseAllEdges" type="App::PropertyBool"><Bool value="true"/></Property>
<Property name="FlipDirection" type="App::PropertyBool"><Bool value="true"/></Property>
</Properties></Object></ObjectData></Document>"#
        )
    }

    fn flip_direction(result: &cadmpeg_ir::codec::DecodeResult) -> bool {
        let feature = result
            .ir()
            .design
            .features
            .iter()
            .find(|feature| crate::test_support::of_object(feature, "Chamfer"))
            .unwrap();
        let cadmpeg_ir::design::feature::FeatureOperation::Chamfer(chamfer) =
            &feature.definition.operation
        else {
            panic!("chamfer")
        };
        let [set] = chamfer.sets.as_slice() else {
            panic!("set")
        };
        match &set.flip {
            Some(cadmpeg_ir::design::dimension::Dimension::Literal(value)) => *value,
            None => chamfer
                .native_options
                .contains_key(&cadmpeg_ir::codec_name!("fcstd:FlipDirection")),
            other => panic!("{other:?}"),
        }
    }

    for (program_version, chamfer_type, expected) in [
        (Some("0.21R1234"), 1, false),
        (Some("0.21R1234"), 2, false),
        (Some("0.21R1234"), 0, true),
        (Some("1.0R1234"), 1, true),
        (None, 1, true),
    ] {
        let result = FcstdCodec
            .decode(
                &mut Cursor::new(archive(&document(program_version, chamfer_type))),
                &DecodeOptions::default(),
            )
            .expect("versioned chamfer");
        assert_eq!(flip_direction(&result), expected);
        assert_valid_document(result.ir());
        assert_eq!(
            crate::test_support::non_component_losses(result.report()).len(),
            usize::from(chamfer_type != 0)
        );
        if program_version.is_some() {
            let conflicting = document(program_version, chamfer_type)
                .replace("<Document ", "<Document programVersion=\"2.0\" ");
            let recovered = FcstdCodec
                .decode(
                    &mut Cursor::new(archive(&conflicting)),
                    &DecodeOptions::default(),
                )
                .unwrap();
            assert_eq!(flip_direction(&recovered), expected);
            assert_eq!(recovered.ir().geometry, result.ir().geometry);
            assert_eq!(recovered.ir().design, result.ir().design);
            assert!(
                crate::test_support::non_component_losses(recovered.report())
                    .iter()
                    .any(|loss| loss.code
                        == crate::loss::FreecadLossCode::ProgramVersionNoncanonical
                            .note("")
                            .code)
            );
        }
    }
}

#[test]
fn transfers_non_default_revolution_branches() {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::feature::FeatureOperation as Operation;
    use cadmpeg_ir::design::ops::shared::{Limit, Span};
    use cadmpeg_ir::design::options::{
        BodyForm, Boolean, BooleanOp as DesignBoolean, LoopNesting, NativeOption,
    };
    use cadmpeg_ir::design::selection::{PickTarget, Picks};
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="7">
 <Object type="Sketcher::SketchObject" name="Sketch" id="1"/>
 <Object type="PartDesign::Revolution" name="ToFirst" id="2"/>
 <Object type="PartDesign::Revolution" name="ToFace" id="3"/>
 <Object type="PartDesign::Revolution" name="TwoAngles" id="4"/>
 <Object type="PartDesign::Revolution" name="Midplane" id="5"/>
 <Object type="PartDesign::Groove" name="ThroughAll" id="6"/>
 <Object type="Part::Revolution" name="Standalone" id="7"/>
</Objects>
<ObjectData Count="7">
 <Object name="Sketch"><Properties Count="0"/></Object>
 <Object name="ToFirst"><Properties Count="4">
  <Property name="Profile" type="App::PropertyLink"><Link value="Sketch"/></Property>
  <Property name="Base" type="App::PropertyVector"><PropertyVector valueX="1" valueY="2" valueZ="3"/></Property>
  <Property name="Axis" type="App::PropertyVector"><PropertyVector valueX="0" valueY="2" valueZ="0"/></Property>
  <Property name="Type" type="App::PropertyEnumeration"><Integer value="2"/></Property>
 </Properties></Object>
 <Object name="ToFace"><Properties Count="5">
  <Property name="Profile" type="App::PropertyLink"><Link value="Sketch"/></Property>
  <Property name="Base" type="App::PropertyVector"><PropertyVector valueX="0" valueY="0" valueZ="0"/></Property>
  <Property name="Axis" type="App::PropertyVector"><PropertyVector valueX="0" valueY="1" valueZ="0"/></Property>
  <Property name="Type" type="App::PropertyEnumeration"><Integer value="3"/></Property>
  <Property name="UpToFace" type="App::PropertyLinkSub"><LinkSub value="Standalone" count="1"><Sub value="Face1"/></LinkSub></Property>
 </Properties></Object>
 <Object name="TwoAngles"><Properties Count="6">
  <Property name="Profile" type="App::PropertyLink"><Link value="Sketch"/></Property>
  <Property name="Base" type="App::PropertyVector"><PropertyVector valueX="0" valueY="0" valueZ="0"/></Property>
  <Property name="Axis" type="App::PropertyVector"><PropertyVector valueX="0" valueY="1" valueZ="0"/></Property>
  <Property name="Type" type="App::PropertyEnumeration"><Integer value="4"/></Property>
  <Property name="Angle" type="App::PropertyAngle"><Float value="120"/></Property>
  <Property name="Angle2" type="App::PropertyAngle"><Float value="30"/></Property>
 </Properties></Object>
 <Object name="Midplane"><Properties Count="10">
  <Property name="Profile" type="App::PropertyLink"><Link value="Sketch"/></Property>
  <Property name="Base" type="App::PropertyVector"><PropertyVector valueX="0" valueY="0" valueZ="0"/></Property>
  <Property name="Axis" type="App::PropertyVector"><PropertyVector valueX="0" valueY="3" valueZ="0"/></Property>
  <Property name="Type" type="App::PropertyEnumeration"><Integer value="0"/></Property>
  <Property name="Angle" type="App::PropertyAngle"><Float value="90"/></Property>
  <Property name="Midplane" type="App::PropertyBool"><Bool value="true"/></Property>
  <Property name="Reversed" type="App::PropertyBool"><Bool value="true"/></Property>
  <Property name="ReferenceAxis" type="App::PropertyLinkSub"><LinkSub value="Sketch" count="1"><Sub value="H_Axis"/></LinkSub></Property>
  <Property name="FuseOrder" type="App::PropertyEnumeration"><Integer value="1"/></Property>
  <Property name="AllowMultiFace" type="App::PropertyBool"><Bool value="false"/></Property>
 </Properties></Object>
 <Object name="ThroughAll"><Properties Count="4">
  <Property name="Profile" type="App::PropertyLink"><Link value="Sketch"/></Property>
  <Property name="Base" type="App::PropertyVector"><PropertyVector valueX="0" valueY="0" valueZ="0"/></Property>
  <Property name="Axis" type="App::PropertyVector"><PropertyVector valueX="0" valueY="1" valueZ="0"/></Property>
  <Property name="Type" type="App::PropertyEnumeration"><Integer value="1"/></Property>
 </Properties></Object>
 <Object name="Standalone"><Properties Count="8">
  <Property name="Source" type="App::PropertyLink"><Link value="Sketch"/></Property>
  <Property name="Base" type="App::PropertyVector"><PropertyVector valueX="0" valueY="0" valueZ="0"/></Property>
  <Property name="Axis" type="App::PropertyVector"><PropertyVector valueX="0" valueY="0" valueZ="4"/></Property>
  <Property name="Angle" type="App::PropertyFloatConstraint"><Float value="45"/></Property>
  <Property name="Symmetric" type="App::PropertyBool"><Bool value="true"/></Property>
  <Property name="Solid" type="App::PropertyBool"><Bool value="true"/></Property>
  <Property name="AxisLink" type="App::PropertyLinkSub"><LinkSub value="Sketch" count="1"><Sub value="Edge1"/></LinkSub></Property>
  <Property name="FaceMakerClass" type="App::PropertyString"><String value="Part::FaceMakerUnified"/></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("revolution branches");
    let feature = |name: &str| {
        result
            .ir()
            .design
            .features
            .iter()
            .find(|feature| crate::test_support::of_object(feature, name))
            .unwrap()
    };
    let revolve = |name: &str| {
        let Operation::Revolve(revolve) = &feature(name).definition.operation else {
            panic!("{name}")
        };
        revolve
    };
    let first = revolve("ToFirst");
    let axis = first.axis.as_ref().unwrap().resolved.as_ref().unwrap();
    assert_eq!(
        axis.origin.get(),
        cadmpeg_ir::math::Point3::new(1.0, 2.0, 3.0)
    );
    assert_eq!(axis.direction.as_raw().y, 1.0);
    assert!(
        matches!(&first.span, Some(Span::Between { end, .. }) if matches!(end.as_ref(), Limit::Next))
    );
    assert!(
        matches!(&revolve("ToFace").span, Some(Span::Between { end, .. }) if matches!(end.as_ref(), Limit::ToGeometry { .. }))
    );
    assert!(
        matches!(&revolve("TwoAngles").span, Some(Span::Between { start, end }) if matches!(start.as_ref(), Limit::Amount(_)) && matches!(end.as_ref(), Limit::Amount(_)))
    );
    let mid = revolve("Midplane");
    let axis = mid.axis.as_ref().unwrap();
    assert_eq!(axis.resolved.as_ref().unwrap().direction.as_raw().y, -1.0);
    assert!(!axis.inputs.is_empty());
    assert!(matches!(mid.span, Some(Span::Symmetric { .. })));
    assert!(matches!(
        mid.native_options.get("fcstd:FuseOrder"),
        Some(NativeOption::Integer(Dimension::Literal(1)))
    ));
    assert_eq!(mid.output.body, Some(BodyForm::Solid));
    assert_eq!(mid.loops, Some(LoopNesting::OneLevel));
    let through = revolve("ThroughAll");
    assert!(
        matches!(&through.span, Some(Span::Between { end, .. }) if matches!(end.as_ref(), Limit::ThroughAll))
    );
    assert!(matches!(
        through.output.boolean,
        Some(Boolean::Apply {
            op: DesignBoolean::Cut,
            ..
        })
    ));
    let standalone = revolve("Standalone");
    assert!(
        matches!(&standalone.profile.picks, Picks::Named(picks) if matches!(picks.as_slice(), [pick] if matches!(&pick.target, PickTarget::Sketch(id) if id.as_str().ends_with("#Sketch"))))
    );
    let axis = standalone.axis.as_ref().unwrap();
    assert_eq!(axis.resolved.as_ref().unwrap().direction.as_raw().z, 1.0);
    assert!(!axis.inputs.is_empty());
    assert!(matches!(standalone.span, Some(Span::Symmetric { .. })));
    assert_eq!(standalone.output.body, Some(BodyForm::Solid));
    assert!(matches!(standalone.output.boolean, Some(Boolean::NewBody)));
    for (name, expected) in [
        ("Angle", 120_f64.to_radians()),
        ("Angle2", 30_f64.to_radians()),
    ] {
        assert!(result.ir().design.parameters.iter().any(|parameter| parameter.owner == Some(cadmpeg_ir::design::parameter::ParameterOwner::Feature(feature("TwoAngles").id.clone())) && parameter.name.as_ref().is_some_and(|actual| actual.as_str() == name) && matches!(&parameter.value, Some(cadmpeg_ir::design::parameter::ParameterValue::Number(value)) if (value.get() - expected).abs() < EPS_PARAMETER_VALUE)), "{name}");
    }
    let properties = result
        .ir()
        .native
        .namespace_any("fcstd")
        .unwrap()
        .arena_as::<crate::native::PropertyRecord>("properties")
        .unwrap();
    for (owner, name, selector) in [
        ("ToFace", "UpToFace", "Face1"),
        ("Midplane", "ReferenceAxis", "H_Axis"),
        ("Standalone", "AxisLink", "Edge1"),
    ] {
        let property = properties
            .iter()
            .find(|property| {
                property.owner.ends_with(&format!("#{owner}")) && property.name == name
            })
            .unwrap();
        assert_eq!(
            property.links()[0].as_ref().unwrap().subelements(),
            [selector]
        );
    }
    assert!(properties
        .iter()
        .any(|property| property.owner.ends_with("#Standalone")
            && property.name == "FaceMakerClass"
            && property.xml.text().contains("Part::FaceMakerUnified")));
}

#[test]
pub(crate) fn transfers_part_and_partdesign_analytic_primitives() {
    use cadmpeg_ir::design::feature::FeatureOperation as Operation;
    use cadmpeg_ir::design::ops::swept::PrimitiveShape;
    use cadmpeg_ir::design::options::{Boolean, BooleanOp};
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="3" Dependencies="1">
 <ObjectDeps Name="Box" Count="0"/>
 <ObjectDeps Name="AddCylinder" Count="1"><Dep Name="Box"/></ObjectDeps>
 <ObjectDeps Name="CutCone" Count="1"><Dep Name="AddCylinder"/></ObjectDeps>
 <Object type="Part::Box" name="Box" id="1"/>
 <Object type="PartDesign::AdditiveCylinder" name="AddCylinder" id="2"/>
 <Object type="PartDesign::SubtractiveCone" name="CutCone" id="3"/>
</Objects>
<ObjectData Count="3">
 <Object name="Box"><Properties Count="3">
  <Property name="Length" type="App::PropertyLength"><Float value="10"/></Property>
  <Property name="Width" type="App::PropertyLength"><Float value="20"/></Property>
  <Property name="Height" type="App::PropertyLength"><Float value="30"/></Property>
 </Properties></Object>
 <Object name="AddCylinder"><Properties Count="3">
  <Property name="Radius" type="App::PropertyLength"><Float value="4"/></Property>
  <Property name="Height" type="App::PropertyLength"><Float value="8"/></Property>
  <Property name="Angle" type="App::PropertyAngle"><Float value="180"/></Property>
 </Properties></Object>
 <Object name="CutCone"><Properties Count="4">
  <Property name="Radius1" type="App::PropertyLength"><Float value="3"/></Property>
  <Property name="Radius2" type="App::PropertyLength"><Float value="0"/></Property>
  <Property name="Height" type="App::PropertyLength"><Float value="6"/></Property>
  <Property name="Angle" type="App::PropertyAngle"><Float value="360"/></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("primitives");
    assert_eq!(result.ir().ir_version(), cadmpeg_ir::IR_VERSION);
    let feature = |name: &str| {
        result
            .ir()
            .design
            .features
            .iter()
            .find(|feature| crate::test_support::of_object(feature, name))
            .unwrap()
    };
    for (name, boolean) in [
        ("Box", None),
        ("AddCylinder", Some(BooleanOp::Join)),
        ("CutCone", Some(BooleanOp::Cut)),
    ] {
        let Operation::Primitive(primitive) = &feature(name).definition.operation else {
            panic!("{name}")
        };
        assert!(matches!(
            (name, &primitive.shape),
            ("Box", PrimitiveShape::Box { .. })
                | ("AddCylinder", PrimitiveShape::Cylinder { .. })
                | ("CutCone", PrimitiveShape::Cone { .. })
        ));
        match boolean {
            None => assert!(matches!(primitive.output.boolean, Some(Boolean::NewBody))),
            Some(expected) => assert!(
                matches!(&primitive.output.boolean, Some(Boolean::Apply { op, .. }) if *op == expected)
            ),
        }
    }
    for (owner, name, expected) in [
        ("Box", "Length", 10.0),
        ("Box", "Width", 20.0),
        ("Box", "Height", 30.0),
        ("AddCylinder", "Radius", 4.0),
        ("AddCylinder", "Height", 8.0),
        ("AddCylinder", "Angle", std::f64::consts::PI),
        ("CutCone", "Radius1", 3.0),
        ("CutCone", "Radius2", 0.0),
        ("CutCone", "Height", 6.0),
        ("CutCone", "Angle", std::f64::consts::TAU),
    ] {
        assert!(result.ir().design.parameters.iter().any(|parameter| parameter.owner == Some(cadmpeg_ir::design::parameter::ParameterOwner::Feature(feature(owner).id.clone())) && parameter.name.as_ref().is_some_and(|value| value.as_str() == name) && matches!(&parameter.value, Some(cadmpeg_ir::design::parameter::ParameterValue::Number(value)) if (value.get() - expected).abs() < EPS_PARAMETER_VALUE)), "{owner}.{name}");
    }
    assert_eq!(
        crate::test_support::non_component_losses(result.report()).len(),
        3
    );
    assert!(result
        .report()
        .losses
        .iter()
        .all(|loss| loss.code.local_code() == "feature.primitive-placement-unresolved"));
    let findings = cadmpeg_check::validate::validate_neutral(result.ir())
        .expect("validate the neutral model")
        .findings;
    assert!(
        findings
            .iter()
            .all(|finding| finding.check != cadmpeg_ir::report::check::Check::GeometricConsistency),
        "{findings:#?}"
    );
}

#[test]
fn retains_vendor_qualified_primitive_like_types_as_native_objects() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1">
 <Object type="Part::VendorBox" name="VendorBox" id="1"/>
</Objects>
<ObjectData Count="1">
 <Object name="VendorBox"><Properties Count="3">
  <Property name="Length" type="App::PropertyLength"><Float value="10"/></Property>
  <Property name="Width" type="App::PropertyLength"><Float value="20"/></Property>
  <Property name="Height" type="App::PropertyLength"><Float value="30"/></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let result = decode_document(document).expect("vendor primitive-like object");
    let objects = native_arena::<crate::native::ObjectRecord>(result.ir(), "objects");
    assert!(objects
        .iter()
        .any(|object| object.type_name == "Part::VendorBox" && object.data.is_some()));
    assert!(result.ir().design.features.is_empty());
}

#[test]
fn transfers_parametric_part_helix_and_spiral_construction() {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::feature::FeatureOperation as Operation;
    use cadmpeg_ir::design::ops::surface::CurveDefinition;
    use cadmpeg_ir::design::ops::swept::{HelixLaw, HelixShape, SpiralLaw};
    use cadmpeg_ir::design::options::{Hand, NativeOption};
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2">
 <Object type="Part::Helix" name="Helix" id="1"/>
 <Object type="Part::Spiral" name="Spiral" id="2"/>
</Objects>
<ObjectData Count="2">
 <Object name="Helix"><Properties Count="7">
  <Property name="Pitch" type="App::PropertyLength"><Float value="4"/></Property>
  <Property name="Height" type="App::PropertyLength"><Float value="20"/></Property>
  <Property name="Radius" type="App::PropertyLength"><Float value="3"/></Property>
  <Property name="Angle" type="App::PropertyAngle"><Float value="12"/></Property>
  <Property name="SegmentLength" type="App::PropertyQuantityConstraint"><Float value="0.5"/></Property>
  <Property name="LocalCoord" type="App::PropertyEnumeration"><Integer value="1"/></Property>
  <Property name="Style" type="App::PropertyEnumeration"><Integer value="1"/></Property>
 </Properties></Object>
 <Object name="Spiral"><Properties Count="4">
  <Property name="Growth" type="App::PropertyLength"><Float value="2"/></Property>
  <Property name="Radius" type="App::PropertyLength"><Float value="5"/></Property>
  <Property name="Rotations" type="App::PropertyQuantity"><Float value="3.5"/></Property>
  <Property name="SegmentLength" type="App::PropertyQuantityConstraint"><Float value="0.25"/></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("parametric curves");
    let feature = |name: &str| {
        result
            .ir()
            .design
            .features
            .iter()
            .find(|feature| crate::test_support::of_object(feature, name))
            .unwrap()
    };
    let Operation::Curve(curve) = &feature("Helix").definition.operation else {
        panic!("helix")
    };
    let CurveDefinition::Helix(helix) = &curve.definition else {
        panic!("helix definition")
    };
    assert!(matches!(
        helix.shape,
        HelixShape::Helix {
            law: Some(HelixLaw::PitchHeight { .. }),
            taper: Some(_),
            ..
        }
    ));
    assert_eq!(helix.hand, Some(Dimension::Literal(Hand::Left)));
    assert!(matches!(
        curve.native_options.get("fcstd:Style"),
        Some(NativeOption::Integer(Dimension::Literal(1)))
    ));
    assert!(curve.native_options.contains_key("fcstd:SegmentLength"));
    let Operation::Curve(curve) = &feature("Spiral").definition.operation else {
        panic!("spiral")
    };
    let CurveDefinition::Helix(spiral) = &curve.definition else {
        panic!("spiral definition")
    };
    assert!(matches!(
        spiral.shape,
        HelixShape::Spiral {
            law: Some(SpiralLaw::PitchTurns { .. })
        }
    ));
    assert!(curve.native_options.contains_key("fcstd:SegmentLength"));
    let Operation::Curve(curve) = &feature("Helix").definition.operation else {
        panic!("unexpected branch")
    };
    let CurveDefinition::Helix(helix) = &curve.definition else {
        panic!("unexpected branch")
    };
    assert!(matches!(
        &helix.shape,
        HelixShape::Helix {
            law: Some(HelixLaw::PitchHeight {
                pitch: Some(Dimension::Parameter(_)),
                height: Some(Dimension::Parameter(_))
            }),
            taper: Some(cadmpeg_ir::design::ops::swept::HelixTaper::Angle(
                Dimension::Parameter(_)
            ))
        }
    ));
    assert!(matches!(
        &helix.start,
        Some(cadmpeg_ir::design::ops::swept::HelixStart::Radius {
            radius: Some(cadmpeg_ir::design::ops::shared::RadialDimension::Radius(
                Dimension::Parameter(_)
            )),
            ..
        })
    ));
    assert!(matches!(
        &spiral.shape,
        HelixShape::Spiral {
            law: Some(SpiralLaw::PitchTurns {
                pitch: Some(Dimension::Parameter(_)),
                turns: Some(Dimension::Parameter(_))
            })
        }
    ));
    assert!(matches!(
        &spiral.start,
        Some(cadmpeg_ir::design::ops::swept::HelixStart::Radius {
            radius: Some(cadmpeg_ir::design::ops::shared::RadialDimension::Radius(
                Dimension::Parameter(_)
            )),
            ..
        })
    ));
    for (owner, name, expected) in [
        ("Helix", "Angle", 12_f64.to_radians()),
        ("Helix", "Radius", 3.0),
        ("Helix", "Pitch", 4.0),
        ("Helix", "Height", 20.0),
        ("Spiral", "Radius", 5.0),
        ("Spiral", "Growth", 2.0),
        ("Spiral", "Rotations", 3.5),
    ] {
        assert!(result.ir().design.parameters.iter().any(|parameter| parameter.owner == Some(cadmpeg_ir::design::parameter::ParameterOwner::Feature(feature(owner).id.clone())) && parameter.name.as_ref().is_some_and(|actual| actual.as_str() == name) && matches!(&parameter.value, Some(cadmpeg_ir::design::parameter::ParameterValue::Number(value)) if (value.get() - expected).abs() < EPS_SCALAR_ROUND_TRIP)), "{owner}.{name}");
    }
    let properties = result
        .ir()
        .native
        .namespace_any("fcstd")
        .unwrap()
        .arena_as::<crate::native::PropertyRecord>("properties")
        .unwrap();
    for (owner, value) in [("Helix", "0.5"), ("Spiral", "0.25")] {
        assert!(properties
            .iter()
            .any(|property| property.owner.ends_with(&format!("#{owner}"))
                && property.name == "SegmentLength"
                && property.xml.text().contains(value)));
    }
    assert!(crate::test_support::non_component_losses(result.report()).is_empty());
}

#[test]
fn transfers_complete_additive_and_outside_subtractive_helices() {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::feature::FeatureOperation as Operation;
    use cadmpeg_ir::design::ops::swept::{HelixLaw, HelixShape, SpiralLaw};
    use cadmpeg_ir::design::options::{Boolean, BooleanOp, Hand, NativeOption};
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="3">
 <Object type="Sketcher::SketchObject" name="Profile" id="1"/>
 <Object type="PartDesign::AdditiveHelix" name="Spring" id="2"/>
 <Object type="PartDesign::SubtractiveHelix" name="OutsideCut" id="3"/>
</Objects>
<ObjectData Count="3">
 <Object name="Profile"><Properties Count="1"><Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property></Properties></Object>
 <Object name="Spring"><Properties Count="14">
  <Property name="Profile" type="App::PropertyLinkSub"><LinkSub value="Profile" count="1"><Sub value=""/></LinkSub></Property>
  <Property name="Base" type="App::PropertyVector"><PropertyVector valueX="1" valueY="2" valueZ="3"/></Property>
  <Property name="Axis" type="App::PropertyVector"><PropertyVector valueX="0" valueY="0" valueZ="1"/></Property>
  <Property name="Mode" type="App::PropertyEnumeration"><Integer value="1"/></Property>
  <Property name="Pitch" type="App::PropertyLength"><Float value="4"/></Property>
  <Property name="Height" type="App::PropertyLength"><Float value="10"/></Property>
  <Property name="Turns" type="App::PropertyFloatConstraint"><Float value="2.5"/></Property>
  <Property name="Growth" type="App::PropertyDistance"><Float value="1"/></Property>
  <Property name="Angle" type="App::PropertyAngle"><Float value="14.0362434679"/></Property>
  <Property name="LeftHanded" type="App::PropertyBool"><Bool value="true"/></Property>
  <Property name="Reversed" type="App::PropertyBool"><Bool value="true"/></Property>
  <Property name="Outside" type="App::PropertyBool"><Bool value="false"/></Property>
  <Property name="Tolerance" type="App::PropertyFloatConstraint"><Float value="0.25"/></Property>
  <Property name="AllowMultiFace" type="App::PropertyBool"><Bool value="false"/></Property>
 </Properties></Object>
 <Object name="OutsideCut"><Properties Count="11">
  <Property name="Profile" type="App::PropertyLinkSub"><LinkSub value="Profile" count="1"><Sub value=""/></LinkSub></Property>
  <Property name="ReferenceAxis" type="App::PropertyLinkSub"><LinkSub value="Profile" count="1"><Sub value="N_Axis"/></LinkSub></Property>
  <Property name="Mode" type="App::PropertyEnumeration"><Integer value="3"/></Property>
  <Property name="Pitch" type="App::PropertyLength"><Float value="0"/></Property>
  <Property name="Height" type="App::PropertyLength"><Float value="0"/></Property>
  <Property name="Turns" type="App::PropertyFloatConstraint"><Float value="3"/></Property>
  <Property name="Growth" type="App::PropertyDistance"><Float value="2"/></Property>
  <Property name="Angle" type="App::PropertyAngle"><Float value="0"/></Property>
  <Property name="LeftHanded" type="App::PropertyBool"><Bool value="false"/></Property>
  <Property name="Reversed" type="App::PropertyBool"><Bool value="false"/></Property>
  <Property name="Outside" type="App::PropertyBool"><Bool value="true"/></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("helical sweeps");
    let feature = |name: &str| {
        result
            .ir()
            .design
            .features
            .iter()
            .find(|feature| crate::test_support::of_object(feature, name))
            .unwrap()
    };
    let Operation::HelicalSweep(spring) = &feature("Spring").definition.operation else {
        panic!("spring")
    };
    assert!(matches!(
        spring.helix.shape,
        HelixShape::Helix {
            law: Some(HelixLaw::PitchTurns { .. }),
            ..
        }
    ));
    assert_eq!(
        spring
            .helix
            .placement
            .resolved
            .as_ref()
            .unwrap()
            .origin
            .get(),
        cadmpeg_ir::math::Point3::new(1.0, 2.0, 3.0)
    );
    assert_eq!(spring.helix.hand, Some(Dimension::Literal(Hand::Left)));
    assert!(!spring.helix.placement.after.is_empty());
    assert!(matches!(
        spring.output.boolean,
        Some(Boolean::Apply {
            op: BooleanOp::Join,
            ..
        })
    ));
    assert!(spring.source_settings.contains_key("fcstd:Tolerance"));
    assert!(matches!(
        spring.native_options.get("fcstd:AllowMultiFace"),
        Some(NativeOption::Bool(Dimension::Literal(false)))
    ));
    let Operation::HelicalSweep(cut) = &feature("OutsideCut").definition.operation else {
        panic!("cut")
    };
    assert!(matches!(
        cut.helix.shape,
        HelixShape::Spiral {
            law: Some(SpiralLaw::PitchTurns { .. })
        }
    ));
    assert_eq!(
        cut.helix
            .placement
            .resolved
            .as_ref()
            .unwrap()
            .z_axis
            .as_raw()
            .z,
        1.0
    );
    assert!(matches!(
        cut.output.boolean,
        Some(Boolean::Apply {
            op: BooleanOp::Intersect,
            ..
        })
    ));
    let stored = |id: &cadmpeg_ir::design::ids::ParameterId| {
        let parameters = &result.ir().design.parameters;
        let parameter = parameters.iter().find(|p| p.id == *id).unwrap();
        match parameter.value {
            Some(cadmpeg_ir::design::parameter::ParameterValue::Number(value)) => value.get(),
            _ => panic!("{parameter:?}"),
        }
    };
    assert!(
        matches!(&spring.helix.shape, HelixShape::Helix { law: Some(HelixLaw::PitchTurns { pitch: Some(Dimension::Parameter(pitch)), turns: Some(Dimension::Parameter(turns)) }), .. } if stored(pitch) == 4.0 && stored(turns) == 2.5)
    );
    assert!(
        matches!(spring.source_settings.get("fcstd:Tolerance"), Some(NativeOption::Real(Dimension::Literal(value))) if value.get() == 0.25)
    );
    assert!(
        matches!(&cut.helix.shape, HelixShape::Spiral { law: Some(SpiralLaw::PitchTurns { pitch: Some(Dimension::Parameter(pitch)), turns: Some(Dimension::Parameter(turns)) }) } if stored(pitch) == 2.0 && stored(turns) == 3.0)
    );
    assert!(crate::test_support::non_component_losses(result.report()).is_empty());
}

mod edge_sets;
mod remaining;

#[test]
fn a_chamfer_type_that_is_no_index_selects_no_type() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2"><Object type="Part::Feature" name="Base"/><Object type="PartDesign::Chamfer" name="Chamfer"/></Objects>
<ObjectData Count="2"><Object name="Base"><Properties Count="0"/></Object>
<Object name="Chamfer"><Properties Count="6">
<Property name="Base" type="App::PropertyLinkSub"><LinkSub value="Base" count="1"><Sub value="Edge1"/></LinkSub></Property>
<Property name="ChamferType" type="App::PropertyEnumeration"><Integer value="1.5"/></Property>
<Property name="Size" type="App::PropertyLength"><Float value="1.5"/></Property>
<Property name="Size2" type="App::PropertyLength"><Float value="2"/></Property>
<Property name="Angle" type="App::PropertyAngle"><Float value="30"/></Property>
<Property name="UseAllEdges" type="App::PropertyBool"><Bool value="true"/></Property>
</Properties></Object></ObjectData></Document>"#;
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("a chamfer type that is no index");
    assert!(!result.ir().design.features.iter().any(|feature| matches!(
        feature.definition.operation,
        cadmpeg_ir::design::feature::FeatureOperation::Chamfer(_)
    )));
}
