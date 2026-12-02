// SPDX-License-Identifier: Apache-2.0
//! Design primitives transfer unit tests.

const EPS_SCALAR_ROUND_TRIP: f64 = 1.0e-12;

use crate::test_support::test_archive::{archive, archive_entries, assert_valid_document};
use crate::FcstdCodec;
use cadmpeg_ir::{Codec, DecodeOptions};
use std::io::Cursor;

#[test]
fn indexed_edges_resolve_only_one_topology_identity() {
    use crate::topology_transfer::TopologyOccurrence;
    let occurrence = |property: &str, index, topology_id: &str| TopologyOccurrence {
        property: property.to_owned(),
        indexed_name: "Edge",
        source_index: index,
        topology_id: topology_id.to_owned(),
    };
    let mut occurrences = vec![
        occurrence("base", 1, "first"),
        occurrence("base", 1, "first"),
        occurrence("base", 2, "second"),
        occurrence("other", 1, "other"),
    ];
    let index = super::super::resolve::index_occurrences(&occurrences);
    assert_eq!(
        index.get(&("base", "Edge", 1)).copied().flatten(),
        Some("first")
    );
    assert_eq!(
        index.get(&("base", "Edge", 2)).copied().flatten(),
        Some("second")
    );
    assert_eq!(index.get(&("base", "Edge", 3)).copied().flatten(), None);
    occurrences.push(occurrence("base", 1, "ambiguous"));
    let index = super::super::resolve::index_occurrences(&occurrences);
    assert_eq!(index.get(&("base", "Edge", 1)).copied().flatten(), None);
}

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
            .find(|feature| feature.name.as_deref() == Some("PartFillet"))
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
                .find(|feature| feature.name.as_deref() == Some(name))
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
            .find(|feature| feature.name.as_deref() == Some(name))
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
    assert_eq!(set.flip, Some(Dimension::Literal(true)));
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
        assert!(result.ir().design.parameters.iter().any(|parameter| parameter.owner == Some(cadmpeg_ir::design::parameter::ParameterOwner::Feature(feature(owner).id.clone())) && parameter.name.as_ref().is_some_and(|actual| actual.as_str() == name) && matches!(&parameter.value, Some(cadmpeg_ir::design::parameter::ParameterValue::Number(value)) if (value.get() - expected).abs() < 1e-12)), "{owner}.{name}");
    }
}

#[test]
fn distinguishes_absent_and_malformed_dress_up_flags() {
    fn document(target: &str, replacement: Option<&str>) -> String {
        let property = |name: &str, value: &str, include: bool| {
            if !include {
                String::new()
            } else if target == name {
                replacement.unwrap_or_default().to_owned()
            } else {
                format!(
                    r#"<Property name="{name}" type="App::PropertyBool"><Bool value="{value}"/></Property>"#
                )
            }
        };
        let fillet_properties = format!(
            r#"<Property name="Base" type="App::PropertyLinkSub"><LinkSub value="Base" count="1"><Sub value="Edge1"/></LinkSub></Property>
<Property name="Radius" type="App::PropertyLength"><Float value="2"/></Property>
{use_all_edges}"#,
            use_all_edges = property("UseAllEdges", "true", true),
        );
        let chamfer_properties = format!(
            r#"<Property name="Base" type="App::PropertyLinkSub"><LinkSub value="Base" count="1"><Sub value="Edge1"/></LinkSub></Property>
<Property name="ChamferType" type="App::PropertyEnumeration"><Integer value="2"/></Property>
<Property name="Size" type="App::PropertyLength"><Float value="1.5"/></Property>
<Property name="Angle" type="App::PropertyAngle"><Float value="30"/></Property>
{use_all_edges}
{flip_direction}"#,
            use_all_edges = property("UseAllEdges", "true", true),
            flip_direction = property("FlipDirection", "false", true),
        );
        let fillet_count = fillet_properties.matches("<Property ").count();
        let chamfer_count = chamfer_properties.matches("<Property ").count();
        format!(
            r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="3"><Object type="Part::Feature" name="Base"/><Object type="PartDesign::Fillet" name="Fillet"/><Object type="PartDesign::Chamfer" name="Chamfer"/></Objects>
<ObjectData Count="3"><Object name="Base"><Properties Count="0"/></Object>
<Object name="Fillet"><Properties Count="{fillet_count}">{fillet_properties}</Properties></Object>
<Object name="Chamfer"><Properties Count="{chamfer_count}">{chamfer_properties}</Properties></Object></ObjectData></Document>"#
        )
    }

    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::feature::FeatureOperation as Operation;
    use cadmpeg_ir::design::ops::dressup::FilletSet;
    use cadmpeg_ir::design::selection::Picks;
    fn definition<'a>(result: &'a cadmpeg_ir::codec::DecodeResult, name: &str) -> &'a Operation {
        &result
            .ir()
            .design
            .features
            .iter()
            .find(|feature| feature.name.as_deref() == Some(name))
            .unwrap()
            .definition
            .operation
    }
    fn assert_fillet(definition: &Operation, all_edges: bool) {
        let Operation::Fillet(fillet) = definition else {
            panic!("fillet")
        };
        let [FilletSet::Edges { edges, .. }] = fillet.sets.as_slice() else {
            panic!("fillet set")
        };
        assert_eq!(matches!(edges.picks, Picks::Rule { .. }), all_edges);
        if !all_edges {
            assert!(matches!(edges.picks, Picks::Named(_)));
        }
    }
    fn assert_chamfer(definition: &Operation, all_edges: bool, flip_direction: bool) {
        let Operation::Chamfer(chamfer) = definition else {
            panic!("chamfer")
        };
        let [set] = chamfer.sets.as_slice() else {
            panic!("chamfer set")
        };
        assert_eq!(set.flip, Some(Dimension::Literal(flip_direction)));
        assert_eq!(matches!(set.edges.picks, Picks::Rule { .. }), all_edges);
        if !all_edges {
            assert!(matches!(set.edges.picks, Picks::Named(_)));
        }
    }

    let malformed_values = [
        r#"<Property name="TARGET" type="App::PropertyString"><String value="true"/></Property>"#,
        r#"<Property name="TARGET" type="App::PropertyInteger"><Integer value="1"/></Property>"#,
        r#"<Property name="TARGET" type="App::PropertyBool"><Bool value="1"/></Property>"#,
        r#"<Property name="TARGET" type="App::PropertyBool"><Wrapper><Bool value="true"/></Wrapper></Property>"#,
        r#"<Property name="TARGET" type="App::PropertyBool"><Bool value="false"/><Bool value="true"/></Property>"#,
    ];
    for target in ["UseAllEdges", "FlipDirection"] {
        let absent = FcstdCodec
            .decode(
                &mut Cursor::new(archive(&document(target, None))),
                &DecodeOptions::default(),
            )
            .expect("absent dress-up flag");
        assert_fillet(definition(&absent, "Fillet"), target != "UseAllEdges");
        assert_chamfer(
            definition(&absent, "Chamfer"),
            target != "UseAllEdges",
            false,
        );
        assert_valid_document(absent.ir());

        let valid_property = format!(
            r#"<Property name="{target}" type="App::PropertyBool"><Bool value="true"/></Property>"#
        );
        let valid = FcstdCodec
            .decode(
                &mut Cursor::new(archive(&document(target, Some(&valid_property)))),
                &DecodeOptions::default(),
            )
            .expect("valid dress-up flag");
        assert_fillet(definition(&valid, "Fillet"), true);
        assert_chamfer(
            definition(&valid, "Chamfer"),
            true,
            target == "FlipDirection",
        );
        assert_valid_document(valid.ir());

        for malformed in malformed_values {
            let replacement = malformed.replace("TARGET", target);
            let result = FcstdCodec
                .decode(
                    &mut Cursor::new(archive(&document(target, Some(&replacement)))),
                    &DecodeOptions::default(),
                )
                .expect("malformed dress-up flag");
            if target == "UseAllEdges" {
                assert!(
                    matches!(definition(&result, "Fillet"), Operation::Native { kind, .. } if kind.as_str() == "fcstd:PartDesign::Fillet")
                );
                assert!(
                    matches!(definition(&result, "Chamfer"), Operation::Native { kind, .. } if kind.as_str() == "fcstd:PartDesign::Chamfer")
                );
                assert_eq!(result.report().losses.len(), 2);
            } else {
                assert_fillet(definition(&result, "Fillet"), true);
                assert!(
                    matches!(definition(&result, "Chamfer"), Operation::Native { kind, .. } if kind.as_str() == "fcstd:PartDesign::Chamfer")
                );
                assert_eq!(result.report().losses.len(), 1);
            }
            assert_valid_document(result.ir());
        }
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
            .find(|feature| feature.name.as_deref() == Some("Chamfer"))
            .unwrap();
        let cadmpeg_ir::design::feature::FeatureOperation::Chamfer(chamfer) =
            &feature.definition.operation
        else {
            panic!("chamfer")
        };
        let [set] = chamfer.sets.as_slice() else {
            panic!("set")
        };
        let Some(cadmpeg_ir::design::dimension::Dimension::Literal(value)) = set.flip else {
            panic!("flip")
        };
        value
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
        assert!(result.report().losses.is_empty());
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
            assert!(recovered.report().losses.iter().any(|loss| loss.code
                == crate::loss::FreecadLossCode::ProgramVersionNoncanonical
                    .note("")
                    .code));
        }
    }
}

#[test]
fn distinguishes_absent_and_malformed_part_extrusion_flags() {
    use cadmpeg_ir::design::feature::FeatureOperation as Operation;
    use cadmpeg_ir::design::ops::shared::Span;
    use cadmpeg_ir::design::ops::swept::ExtrudeDirection;
    use cadmpeg_ir::design::options::BodyForm;
    fn operation(result: &cadmpeg_ir::codec::DecodeResult) -> &Operation {
        &result
            .ir()
            .design
            .features
            .iter()
            .find(|feature| feature.name.as_deref() == Some("Extrusion"))
            .unwrap()
            .definition
            .operation
    }
    let base_properties = [
        (
            "Solid",
            r#"<Property name="Solid" type="App::PropertyBool"><Bool value="false"/></Property>"#,
        ),
        (
            "Reversed",
            r#"<Property name="Reversed" type="App::PropertyBool"><Bool value="false"/></Property>"#,
        ),
        (
            "Symmetric",
            r#"<Property name="Symmetric" type="App::PropertyBool"><Bool value="false"/></Property>"#,
        ),
    ];
    let document = |target: &str, replacement: Option<&str>| {
        let mut properties = String::from(
            r#"<Property name="Base" type="App::PropertyLink"><Link value="Profile"/></Property><Property name="Dir" type="App::PropertyVector"><PropertyVector valueX="0" valueY="0" valueZ="8"/></Property><Property name="DirMode" type="App::PropertyEnumeration"><Integer value="0"/></Property><Property name="LengthFwd" type="App::PropertyDistance"><Float value="6"/></Property><Property name="LengthRev" type="App::PropertyDistance"><Float value="2"/></Property><Property name="TaperAngle" type="App::PropertyAngle"><Float value="0"/></Property><Property name="TaperAngleRev" type="App::PropertyAngle"><Float value="0"/></Property>"#,
        );
        for (name, property) in base_properties {
            if name != target {
                properties.push_str(property);
            }
        }
        if let Some(replacement) = replacement {
            properties.push_str(replacement);
        }
        format!(
            r#"<Document SchemaVersion="4" FileVersion="1"><Objects Count="2"><Object type="Part::Feature" name="Profile" id="1"/><Object type="Part::Extrusion" name="Extrusion" id="2"/></Objects><ObjectData Count="2"><Object name="Profile"><Properties Count="0"/></Object><Object name="Extrusion"><Properties Count="{count}">{properties}</Properties></Object></ObjectData></Document>"#,
            count = properties.matches("<Property ").count(),
        )
    };
    let decode = |document: &str| {
        FcstdCodec
            .decode(
                &mut Cursor::new(archive(document)),
                &DecodeOptions::default(),
            )
            .expect("extrusion flag document")
    };
    let assert_native = |result: &cadmpeg_ir::codec::DecodeResult| {
        assert!(
            matches!(operation(result), Operation::Native { kind, .. } if kind.as_str() == "fcstd:Part::Extrusion")
        );
        crate::test_support::assert_native_feature_losses(
            result,
            &["Extrusion"],
            "feature.native-kind-retained",
            false,
        );
    };
    for target in ["Solid", "Reversed", "Symmetric"] {
        let result = decode(&document(target, None));
        assert!(result.report().losses.is_empty(), "{target}");
        let Operation::Extrude(extrude) = operation(&result) else {
            panic!("{target}")
        };
        match target {
            "Solid" => assert_eq!(extrude.output.body, Some(BodyForm::Sheet)),
            "Reversed" => assert!(
                matches!(&extrude.direction, Some(ExtrudeDirection::Along { direction, .. }) if direction.resolved.as_ref().unwrap().as_raw().z == 1.0)
            ),
            "Symmetric" => assert!(matches!(extrude.span, Some(Span::Between { .. }))),
            _ => unreachable!(),
        }
    }
    let valid = [
        (
            "Solid",
            r#"<Property name="Solid" type="App::PropertyBool"><Bool value="true"/></Property>"#,
        ),
        (
            "Reversed",
            r#"<Property name="Reversed" type="App::PropertyBool"><Bool value="true"/></Property>"#,
        ),
        (
            "Symmetric",
            r#"<Property name="Symmetric" type="App::PropertyBool"><Bool value="true"/></Property>"#,
        ),
    ];
    for (target, replacement) in valid {
        let result = decode(&document(target, Some(replacement)));
        assert!(result.report().losses.is_empty(), "{target}");
        let Operation::Extrude(extrude) = operation(&result) else {
            panic!("{target}")
        };
        match target {
            "Solid" => assert_eq!(extrude.output.body, Some(BodyForm::Solid)),
            "Reversed" => assert!(
                matches!(&extrude.direction, Some(ExtrudeDirection::Along { direction, .. }) if direction.resolved.as_ref().unwrap().as_raw().z == -1.0)
            ),
            "Symmetric" => assert!(matches!(extrude.span, Some(Span::Symmetric { .. }))),
            _ => unreachable!(),
        }
    }

    let malformed_values = [
        ("App::PropertyString", r#"<String value="false"/>"#),
        ("App::PropertyInteger", r#"<Integer value="0"/>"#),
        ("App::PropertyBool", r#"<Bool value="bad"/>"#),
        (
            "App::PropertyBool",
            r#"<Wrapper><Bool value="false"/></Wrapper>"#,
        ),
        (
            "App::PropertyBool",
            r#"<Bool value="false"/><Bool value="true"/>"#,
        ),
        ("App::PropertyBool", r#"<Bool value="1"/>"#),
        ("App::PropertyBool", r#"<Bool value="0"/>"#),
        ("App::PropertyBool", r#"<Bool value="2"/>"#),
    ];
    for target in ["Solid", "Reversed", "Symmetric"] {
        for (type_name, value) in malformed_values {
            let replacement =
                format!(r#"<Property name="{target}" type="{type_name}">{value}</Property>"#);
            assert_native(&decode(&document(target, Some(&replacement))));
        }
    }
}

#[test]
fn distinguishes_absent_and_malformed_revolution_flags() {
    use cadmpeg_ir::design::feature::FeatureOperation as Operation;
    use cadmpeg_ir::design::ops::shared::Span;
    use cadmpeg_ir::design::options::{BodyForm, LoopNesting};
    fn operation<'a>(result: &'a cadmpeg_ir::codec::DecodeResult, name: &str) -> &'a Operation {
        &result
            .ir()
            .design
            .features
            .iter()
            .find(|feature| feature.name.as_deref() == Some(name))
            .unwrap()
            .definition
            .operation
    }
    let part_design_flags = [
        (
            "Midplane",
            r#"<Property name="Midplane" type="App::PropertyBool"><Bool value="false"/></Property>"#,
        ),
        (
            "Reversed",
            r#"<Property name="Reversed" type="App::PropertyBool"><Bool value="false"/></Property>"#,
        ),
        (
            "AllowMultiFace",
            r#"<Property name="AllowMultiFace" type="App::PropertyBool"><Bool value="true"/></Property>"#,
        ),
    ];
    let standalone_flags = [
        (
            "Symmetric",
            r#"<Property name="Symmetric" type="App::PropertyBool"><Bool value="false"/></Property>"#,
        ),
        (
            "Solid",
            r#"<Property name="Solid" type="App::PropertyBool"><Bool value="false"/></Property>"#,
        ),
    ];
    let properties = |name: &str, target_name: &str, target: &str, replacement: Option<&str>| {
        let mut value = if name == "PartDesignRevolution" {
            String::from(
                r#"<Property name="Profile" type="App::PropertyLink"><Link value="Sketch"/></Property><Property name="Base" type="App::PropertyVector"><PropertyVector valueX="0" valueY="0" valueZ="0"/></Property><Property name="Axis" type="App::PropertyVector"><PropertyVector valueX="0" valueY="1" valueZ="0"/></Property><Property name="Type" type="App::PropertyEnumeration"><Integer value="0"/></Property><Property name="Angle" type="App::PropertyAngle"><Float value="90"/></Property>"#,
            )
        } else {
            String::from(
                r#"<Property name="Source" type="App::PropertyLink"><Link value="Sketch"/></Property><Property name="Base" type="App::PropertyVector"><PropertyVector valueX="0" valueY="0" valueZ="0"/></Property><Property name="Axis" type="App::PropertyVector"><PropertyVector valueX="0" valueY="1" valueZ="0"/></Property><Property name="Angle" type="App::PropertyAngle"><Float value="120"/></Property>"#,
            )
        };
        let flags = if name == "PartDesignRevolution" {
            &part_design_flags[..]
        } else {
            &standalone_flags[..]
        };
        for &(property_name, property) in flags {
            if !(name == target_name && property_name == target) {
                value.push_str(property);
            }
        }
        if name == target_name {
            if let Some(replacement) = replacement {
                value.push_str(replacement);
            }
        }
        value
    };
    let document = |target_name: &str, target: &str, replacement: Option<&str>| {
        let design = properties("PartDesignRevolution", target_name, target, replacement);
        let standalone = properties("StandaloneRevolution", target_name, target, replacement);
        format!(
            r#"<Document SchemaVersion="4" FileVersion="1"><Objects Count="3"><Object type="Sketcher::SketchObject" name="Sketch" id="1"/><Object type="PartDesign::Revolution" name="PartDesignRevolution" id="2"/><Object type="Part::Revolution" name="StandaloneRevolution" id="3"/></Objects><ObjectData Count="3"><Object name="Sketch"><Properties Count="0"/></Object><Object name="PartDesignRevolution"><Properties Count="{design_count}">{design}</Properties></Object><Object name="StandaloneRevolution"><Properties Count="{standalone_count}">{standalone}</Properties></Object></ObjectData></Document>"#,
            design_count = design.matches("<Property ").count(),
            standalone_count = standalone.matches("<Property ").count(),
        )
    };
    let decode = |document: &str| {
        FcstdCodec
            .decode(
                &mut Cursor::new(archive(document)),
                &DecodeOptions::default(),
            )
            .expect("revolution flag document")
    };
    let assert_native = |result: &cadmpeg_ir::codec::DecodeResult, name: &str, kind: &str| {
        assert!(
            matches!(operation(result, name), Operation::Native { kind: value, .. } if value.as_str() == format!("fcstd:{kind}"))
        );
        crate::test_support::assert_native_feature_losses(
            result,
            &[name],
            "feature.revolution-not-transferred",
            false,
        );
    };
    for (name, target) in [
        ("PartDesignRevolution", "Midplane"),
        ("PartDesignRevolution", "Reversed"),
        ("PartDesignRevolution", "AllowMultiFace"),
        ("StandaloneRevolution", "Symmetric"),
        ("StandaloneRevolution", "Solid"),
    ] {
        let result = decode(&document(name, target, None));
        assert!(result.report().losses.is_empty(), "{name}.{target}");
        let Operation::Revolve(revolve) = operation(&result, name) else {
            panic!("{name}")
        };
        match target {
            "Midplane" | "Symmetric" => assert!(matches!(revolve.span, Some(Span::Between { .. }))),
            "Reversed" => assert_eq!(
                revolve
                    .axis
                    .as_ref()
                    .unwrap()
                    .resolved
                    .as_ref()
                    .unwrap()
                    .direction
                    .as_raw()
                    .y,
                1.0
            ),
            "AllowMultiFace" => assert_eq!(revolve.loops, None),
            "Solid" => assert_eq!(revolve.output.body, Some(BodyForm::Sheet)),
            _ => unreachable!(),
        }
    }
    let valid = [
        (
            "PartDesignRevolution",
            "Midplane",
            r#"<Property name="Midplane" type="App::PropertyBool"><Bool value="true"/></Property>"#,
        ),
        (
            "PartDesignRevolution",
            "Reversed",
            r#"<Property name="Reversed" type="App::PropertyBool"><Bool value="true"/></Property>"#,
        ),
        (
            "PartDesignRevolution",
            "AllowMultiFace",
            r#"<Property name="AllowMultiFace" type="App::PropertyBool"><Bool value="false"/></Property>"#,
        ),
        (
            "StandaloneRevolution",
            "Symmetric",
            r#"<Property name="Symmetric" type="App::PropertyBool"><Bool value="true"/></Property>"#,
        ),
        (
            "StandaloneRevolution",
            "Solid",
            r#"<Property name="Solid" type="App::PropertyBool"><Bool value="true"/></Property>"#,
        ),
    ];
    for (name, target, replacement) in valid {
        let result = decode(&document(name, target, Some(replacement)));
        assert!(result.report().losses.is_empty(), "{name}.{target}");
        let Operation::Revolve(revolve) = operation(&result, name) else {
            panic!("{name}")
        };
        match target {
            "Midplane" | "Symmetric" => {
                assert!(matches!(revolve.span, Some(Span::Symmetric { .. })));
            }
            "Reversed" => assert_eq!(
                revolve
                    .axis
                    .as_ref()
                    .unwrap()
                    .resolved
                    .as_ref()
                    .unwrap()
                    .direction
                    .as_raw()
                    .y,
                -1.0
            ),
            "AllowMultiFace" => assert_eq!(revolve.loops, Some(LoopNesting::OneLevel)),
            "Solid" => assert_eq!(revolve.output.body, Some(BodyForm::Solid)),
            _ => unreachable!(),
        }
    }

    let malformed_values = [
        ("App::PropertyString", r#"<String value="false"/>"#),
        ("App::PropertyInteger", r#"<Integer value="0"/>"#),
        ("App::PropertyBool", r#"<Bool value="bad"/>"#),
        (
            "App::PropertyBool",
            r#"<Wrapper><Bool value="false"/></Wrapper>"#,
        ),
        (
            "App::PropertyBool",
            r#"<Bool value="false"/><Bool value="true"/>"#,
        ),
        ("App::PropertyBool", r#"<Bool value="1"/>"#),
        ("App::PropertyBool", r#"<Bool value="0"/>"#),
        ("App::PropertyBool", r#"<Bool value="2"/>"#),
    ];
    for (name, target) in [
        ("PartDesignRevolution", "Midplane"),
        ("PartDesignRevolution", "Reversed"),
        ("PartDesignRevolution", "AllowMultiFace"),
        ("StandaloneRevolution", "Symmetric"),
        ("StandaloneRevolution", "Solid"),
    ] {
        for (type_name, value) in malformed_values {
            let replacement =
                format!(r#"<Property name="{target}" type="{type_name}">{value}</Property>"#);
            assert_native(
                &decode(&document(name, target, Some(&replacement))),
                name,
                if name == "PartDesignRevolution" {
                    "PartDesign::Revolution"
                } else {
                    "Part::Revolution"
                },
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
            .find(|feature| feature.name.as_deref() == Some(name))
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
        assert!(result.ir().design.parameters.iter().any(|parameter| parameter.owner == Some(cadmpeg_ir::design::parameter::ParameterOwner::Feature(feature("TwoAngles").id.clone())) && parameter.name.as_ref().is_some_and(|actual| actual.as_str() == name) && matches!(&parameter.value, Some(cadmpeg_ir::design::parameter::ParameterValue::Number(value)) if (value.get() - expected).abs() < 1e-12)), "{name}");
    }
    let properties = result
        .ir()
        .native
        .namespace("fcstd")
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
            .find(|feature| feature.name.as_deref() == Some(name))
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
        assert!(result.ir().design.parameters.iter().any(|parameter| parameter.owner == Some(cadmpeg_ir::design::parameter::ParameterOwner::Feature(feature(owner).id.clone())) && parameter.name.as_ref().is_some_and(|value| value.as_str() == name) && matches!(&parameter.value, Some(cadmpeg_ir::design::parameter::ParameterValue::Number(value)) if (value.get() - expected).abs() < 1e-12)), "{owner}.{name}");
    }
    assert_eq!(result.report().losses.len(), 3);
    assert!(result
        .report()
        .losses
        .iter()
        .all(|loss| loss.code.local_code() == "feature.primitive-placement-unresolved"));
    let findings = cadmpeg_ir::validate_neutral(result.ir(), Vec::new())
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
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("vendor primitive-like object");
    let objects = result
        .ir()
        .native
        .namespace("fcstd")
        .expect("native namespace")
        .arena_as::<crate::native::ObjectRecord>("objects")
        .expect("objects");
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
            .find(|feature| feature.name.as_deref() == Some(name))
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
        unreachable!()
    };
    let CurveDefinition::Helix(helix) = &curve.definition else {
        unreachable!()
    };
    assert!(
        matches!(&helix.shape, HelixShape::Helix { law: Some(HelixLaw::PitchHeight { pitch: Some(Dimension::Literal(pitch)), height: Some(Dimension::Literal(height)) }), taper: Some(cadmpeg_ir::design::ops::swept::HelixTaper::Angle(Dimension::Parameter(_))) } if pitch.get() == 4.0 && height.get() == 20.0)
    );
    assert!(matches!(
        &helix.start,
        Some(cadmpeg_ir::design::ops::swept::HelixStart::Radius {
            radius: Some(cadmpeg_ir::design::ops::shared::RadialDimension::Radius(
                Dimension::Parameter(_)
            )),
            ..
        })
    ));
    assert!(
        matches!(&spiral.shape, HelixShape::Spiral { law: Some(SpiralLaw::PitchTurns { pitch: Some(Dimension::Literal(pitch)), turns: Some(Dimension::Literal(turns)) }) } if pitch.get() == 2.0 && turns.get() == 3.5)
    );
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
        ("Spiral", "Radius", 5.0),
    ] {
        assert!(result.ir().design.parameters.iter().any(|parameter| parameter.owner == Some(cadmpeg_ir::design::parameter::ParameterOwner::Feature(feature(owner).id.clone())) && parameter.name.as_ref().is_some_and(|actual| actual.as_str() == name) && matches!(&parameter.value, Some(cadmpeg_ir::design::parameter::ParameterValue::Number(value)) if (value.get() - expected).abs() < EPS_SCALAR_ROUND_TRIP)), "{owner}.{name}");
    }
    let properties = result
        .ir()
        .native
        .namespace("fcstd")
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
    assert!(result.report().losses.is_empty());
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
            .find(|feature| feature.name.as_deref() == Some(name))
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
    assert!(
        matches!(&spring.helix.shape, HelixShape::Helix { law: Some(HelixLaw::PitchTurns { pitch: Some(Dimension::Literal(pitch)), turns: Some(Dimension::Literal(turns)) }), .. } if pitch.get() == 4.0 && turns.get() == 2.5)
    );
    assert!(
        matches!(spring.source_settings.get("fcstd:Tolerance"), Some(NativeOption::Real(Dimension::Literal(value))) if value.get() == 0.25)
    );
    assert!(
        matches!(&cut.helix.shape, HelixShape::Spiral { law: Some(SpiralLaw::PitchTurns { pitch: Some(Dimension::Literal(pitch)), turns: Some(Dimension::Literal(turns)) }) } if pitch.get() == 2.0 && turns.get() == 3.0)
    );
    assert!(result.report().losses.is_empty());
}

#[test]
fn distinguishes_absent_and_malformed_helix_carriers() {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::feature::FeatureOperation as Operation;
    use cadmpeg_ir::design::ops::surface::CurveDefinition;
    use cadmpeg_ir::design::ops::swept::{HelixLaw, HelixShape};
    use cadmpeg_ir::design::options::{Boolean, BooleanOp, Hand};
    fn operation<'a>(result: &'a cadmpeg_ir::codec::DecodeResult, name: &str) -> &'a Operation {
        &result
            .ir()
            .design
            .features
            .iter()
            .find(|feature| feature.name.as_deref() == Some(name))
            .unwrap()
            .definition
            .operation
    }
    fn document(mutation: Option<(&str, &str, &str)>) -> String {
        let choose = |object: &str, name: &str, default: &str| {
            mutation
                .filter(|(target_object, target_name, _)| {
                    *target_object == object && *target_name == name
                })
                .map_or_else(
                    || default.to_owned(),
                    |(_, _, replacement)| replacement.to_owned(),
                )
        };
        let part_helix = [
            choose(
                "PartHelix",
                "Pitch",
                r#"<Property name="Pitch" type="App::PropertyLength"><Float value="4"/></Property>"#,
            ),
            choose(
                "PartHelix",
                "Height",
                r#"<Property name="Height" type="App::PropertyLength"><Float value="20"/></Property>"#,
            ),
            choose(
                "PartHelix",
                "Radius",
                r#"<Property name="Radius" type="App::PropertyLength"><Float value="3"/></Property>"#,
            ),
            choose(
                "PartHelix",
                "Angle",
                r#"<Property name="Angle" type="App::PropertyAngle"><Float value="12"/></Property>"#,
            ),
            choose(
                "PartHelix",
                "SegmentLength",
                r#"<Property name="SegmentLength" type="App::PropertyQuantityConstraint"><Float value="0.5"/></Property>"#,
            ),
            choose(
                "PartHelix",
                "LocalCoord",
                r#"<Property name="LocalCoord" type="App::PropertyEnumeration"><Integer value="1"/></Property>"#,
            ),
            choose(
                "PartHelix",
                "Style",
                r#"<Property name="Style" type="App::PropertyEnumeration"><Integer value="1"/></Property>"#,
            ),
        ]
        .join("");
        let spiral = [
            choose(
                "Spiral",
                "Growth",
                r#"<Property name="Growth" type="App::PropertyLength"><Float value="2"/></Property>"#,
            ),
            choose(
                "Spiral",
                "Radius",
                r#"<Property name="Radius" type="App::PropertyLength"><Float value="5"/></Property>"#,
            ),
            choose(
                "Spiral",
                "Rotations",
                r#"<Property name="Rotations" type="App::PropertyQuantityConstraint"><Float value="3.5"/></Property>"#,
            ),
            choose(
                "Spiral",
                "SegmentLength",
                r#"<Property name="SegmentLength" type="App::PropertyQuantityConstraint"><Float value="0.25"/></Property>"#,
            ),
        ]
        .join("");
        let additive = [
            r#"<Property name="Profile" type="App::PropertyLink"><Link value="Profile"/></Property>"#
                .to_owned(),
            r#"<Property name="Base" type="App::PropertyVector"><PropertyVector valueX="1" valueY="2" valueZ="3"/></Property>"#
                .to_owned(),
            r#"<Property name="Axis" type="App::PropertyVector"><PropertyVector valueX="0" valueY="0" valueZ="1"/></Property>"#
                .to_owned(),
            choose(
                "AdditiveHelix",
                "Mode",
                r#"<Property name="Mode" type="App::PropertyEnumeration"><Integer value="1"/></Property>"#,
            ),
            choose(
                "AdditiveHelix",
                "Pitch",
                r#"<Property name="Pitch" type="App::PropertyLength"><Float value="4"/></Property>"#,
            ),
            choose(
                "AdditiveHelix",
                "Height",
                r#"<Property name="Height" type="App::PropertyLength"><Float value="10"/></Property>"#,
            ),
            choose(
                "AdditiveHelix",
                "Turns",
                r#"<Property name="Turns" type="App::PropertyFloatConstraint"><Float value="2.5"/></Property>"#,
            ),
            choose(
                "AdditiveHelix",
                "Growth",
                r#"<Property name="Growth" type="App::PropertyDistance"><Float value="1"/></Property>"#,
            ),
            choose(
                "AdditiveHelix",
                "Angle",
                r#"<Property name="Angle" type="App::PropertyAngle"><Float value="14"/></Property>"#,
            ),
            choose(
                "AdditiveHelix",
                "LeftHanded",
                r#"<Property name="LeftHanded" type="App::PropertyBool"><Bool value="true"/></Property>"#,
            ),
            choose(
                "AdditiveHelix",
                "Reversed",
                r#"<Property name="Reversed" type="App::PropertyBool"><Bool value="true"/></Property>"#,
            ),
            choose(
                "AdditiveHelix",
                "Outside",
                r#"<Property name="Outside" type="App::PropertyBool"><Bool value="false"/></Property>"#,
            ),
            choose(
                "AdditiveHelix",
                "Tolerance",
                r#"<Property name="Tolerance" type="App::PropertyFloatConstraint"><Float value="0.25"/></Property>"#,
            ),
            choose(
                "AdditiveHelix",
                "AllowMultiFace",
                r#"<Property name="AllowMultiFace" type="App::PropertyBool"><Bool value="false"/></Property>"#,
            ),
        ]
        .join("");
        let subtractive = [
            r#"<Property name="Profile" type="App::PropertyLink"><Link value="Profile"/></Property>"#
                .to_owned(),
            r#"<Property name="Base" type="App::PropertyVector"><PropertyVector valueX="0" valueY="0" valueZ="0"/></Property>"#
                .to_owned(),
            r#"<Property name="Axis" type="App::PropertyVector"><PropertyVector valueX="0" valueY="0" valueZ="1"/></Property>"#
                .to_owned(),
            choose(
                "SubtractiveHelix",
                "Mode",
                r#"<Property name="Mode" type="App::PropertyEnumeration"><Integer value="3"/></Property>"#,
            ),
            choose(
                "SubtractiveHelix",
                "Pitch",
                r#"<Property name="Pitch" type="App::PropertyLength"><Float value="10"/></Property>"#,
            ),
            choose(
                "SubtractiveHelix",
                "Height",
                r#"<Property name="Height" type="App::PropertyLength"><Float value="10"/></Property>"#,
            ),
            choose(
                "SubtractiveHelix",
                "Turns",
                r#"<Property name="Turns" type="App::PropertyFloatConstraint"><Float value="3"/></Property>"#,
            ),
            choose(
                "SubtractiveHelix",
                "Growth",
                r#"<Property name="Growth" type="App::PropertyDistance"><Float value="2"/></Property>"#,
            ),
            choose(
                "SubtractiveHelix",
                "Angle",
                r#"<Property name="Angle" type="App::PropertyAngle"><Float value="0"/></Property>"#,
            ),
            choose(
                "SubtractiveHelix",
                "LeftHanded",
                r#"<Property name="LeftHanded" type="App::PropertyBool"><Bool value="false"/></Property>"#,
            ),
            choose(
                "SubtractiveHelix",
                "Reversed",
                r#"<Property name="Reversed" type="App::PropertyBool"><Bool value="false"/></Property>"#,
            ),
            choose(
                "SubtractiveHelix",
                "Outside",
                r#"<Property name="Outside" type="App::PropertyBool"><Bool value="true"/></Property>"#,
            ),
            choose(
                "SubtractiveHelix",
                "Tolerance",
                r#"<Property name="Tolerance" type="App::PropertyFloatConstraint"><Float value="0.25"/></Property>"#,
            ),
            choose(
                "SubtractiveHelix",
                "AllowMultiFace",
                r#"<Property name="AllowMultiFace" type="App::PropertyBool"><Bool value="false"/></Property>"#,
            ),
        ]
        .join("");
        format!(
            r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="5">
 <Object type="Part::Helix" name="PartHelix" id="1"/>
 <Object type="Part::Spiral" name="Spiral" id="2"/>
 <Object type="Sketcher::SketchObject" name="Profile" id="3"/>
 <Object type="PartDesign::AdditiveHelix" name="AdditiveHelix" id="4"/>
 <Object type="PartDesign::SubtractiveHelix" name="SubtractiveHelix" id="5"/>
</Objects>
<ObjectData Count="5">
 <Object name="PartHelix"><Properties Count="{part_helix_count}">{part_helix}</Properties></Object>
 <Object name="Spiral"><Properties Count="{spiral_count}">{spiral}</Properties></Object>
 <Object name="Profile"><Properties Count="1"><Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property></Properties></Object>
 <Object name="AdditiveHelix"><Properties Count="{additive_count}">{additive}</Properties></Object>
 <Object name="SubtractiveHelix"><Properties Count="{subtractive_count}">{subtractive}</Properties></Object>
</ObjectData></Document>"#,
            part_helix_count = part_helix.matches("<Property ").count(),
            spiral_count = spiral.matches("<Property ").count(),
            additive_count = additive.matches("<Property ").count(),
            subtractive_count = subtractive.matches("<Property ").count(),
        )
    }

    let decode = |document: &str| {
        FcstdCodec
            .decode(
                &mut Cursor::new(archive(document)),
                &DecodeOptions::default(),
            )
            .expect("helix carrier document")
    };
    let assert_native = |result: &cadmpeg_ir::codec::DecodeResult, name: &str, kind: &str| {
        assert!(
            matches!(operation(result, name), Operation::Native { kind: value, .. } if value.as_str() == format!("fcstd:{kind}"))
        );
        crate::test_support::assert_native_feature_losses(
            result,
            &[name],
            "feature.native-kind-retained",
            false,
        );
    };
    for (object, name) in [
        ("PartHelix", "LocalCoord"),
        ("PartHelix", "Style"),
        ("PartHelix", "SegmentLength"),
        ("Spiral", "SegmentLength"),
        ("AdditiveHelix", "Mode"),
        ("AdditiveHelix", "LeftHanded"),
        ("AdditiveHelix", "Reversed"),
        ("AdditiveHelix", "Outside"),
        ("AdditiveHelix", "Tolerance"),
        ("AdditiveHelix", "AllowMultiFace"),
        ("SubtractiveHelix", "Outside"),
    ] {
        let result = decode(&document(Some((object, name, ""))));
        assert!(result.report().losses.is_empty(), "{object}.{name}");
        match (object, name, operation(&result, object)) {
            ("PartHelix", "LocalCoord", Operation::Curve(curve)) => {
                let CurveDefinition::Helix(helix) = &curve.definition else {
                    panic!("helix")
                };
                assert_eq!(helix.hand, Some(Dimension::Literal(Hand::Right)));
            }
            ("PartHelix", "Style", Operation::Curve(curve)) => {
                assert!(!curve.native_options.contains_key("fcstd:Style"));
            }
            ("PartHelix" | "Spiral", "SegmentLength", Operation::Curve(curve)) => {
                assert!(!curve.native_options.contains_key("fcstd:SegmentLength"));
            }
            ("AdditiveHelix", "Mode", Operation::HelicalSweep(sweep)) => assert!(matches!(
                sweep.helix.shape,
                HelixShape::Helix {
                    law: Some(HelixLaw::PitchHeight { .. }),
                    ..
                }
            )),
            ("AdditiveHelix", "LeftHanded", Operation::HelicalSweep(sweep)) => {
                assert_eq!(sweep.helix.hand, Some(Dimension::Literal(Hand::Right)));
            }
            ("AdditiveHelix", "Reversed", Operation::HelicalSweep(sweep)) => {
                assert!(sweep.helix.placement.after.is_empty());
            }
            ("AdditiveHelix", "Outside", Operation::HelicalSweep(sweep)) => assert!(matches!(
                sweep.output.boolean,
                Some(Boolean::Apply {
                    op: BooleanOp::Join,
                    ..
                })
            )),
            ("AdditiveHelix", "Tolerance", Operation::HelicalSweep(sweep)) => {
                assert!(!sweep.source_settings.contains_key("fcstd:Tolerance"));
            }
            ("AdditiveHelix", "AllowMultiFace", Operation::HelicalSweep(sweep)) => {
                assert!(!sweep.native_options.contains_key("fcstd:AllowMultiFace"));
            }
            ("SubtractiveHelix", "Outside", Operation::HelicalSweep(sweep)) => assert!(matches!(
                sweep.output.boolean,
                Some(Boolean::Apply {
                    op: BooleanOp::Cut,
                    ..
                })
            )),
            _ => panic!("{object}.{name}"),
        }
    }

    let malformed_enumerations = [
        ("App::PropertyString", r#"<String value="1"/>"#),
        ("App::PropertyInteger", r#"<Integer value="1"/>"#),
        ("App::PropertyEnumeration", r#"<Integer value="bad"/>"#),
        (
            "App::PropertyEnumeration",
            r#"<Wrapper><Integer value="1"/></Wrapper>"#,
        ),
        (
            "App::PropertyEnumeration",
            r#"<Integer value="0"/><Integer value="1"/>"#,
        ),
        ("App::PropertyEnumeration", r#"<Integer value="-1"/>"#),
        ("App::PropertyEnumeration", r#"<Integer value="99"/>"#),
    ];
    for (object, name) in [
        ("PartHelix", "LocalCoord"),
        ("PartHelix", "Style"),
        ("AdditiveHelix", "Mode"),
    ] {
        for (type_name, value) in malformed_enumerations {
            let replacement =
                format!(r#"<Property name="{name}" type="{type_name}">{value}</Property>"#);
            let result = decode(&document(Some((object, name, &replacement))));
            assert_native(
                &result,
                object,
                if object == "PartHelix" {
                    "Part::Helix"
                } else {
                    "PartDesign::AdditiveHelix"
                },
            );
        }
    }

    let malformed_quantities = [
        ("App::PropertyQuantity", r#"<Float value="0.5"/>"#),
        ("App::PropertyQuantityConstraint", r#"<Float value="bad"/>"#),
        (
            "App::PropertyQuantityConstraint",
            r#"<Wrapper><Float value="0.5"/></Wrapper>"#,
        ),
        (
            "App::PropertyQuantityConstraint",
            r#"<Float value="0.5"/><Float value="0.25"/>"#,
        ),
    ];
    for (type_name, value) in malformed_quantities {
        let replacement =
            format!(r#"<Property name="SegmentLength" type="{type_name}">{value}</Property>"#);
        let result = decode(&document(Some((
            "PartHelix",
            "SegmentLength",
            &replacement,
        ))));
        assert_native(&result, "PartHelix", "Part::Helix");
    }

    let malformed_booleans = [
        ("App::PropertyString", r#"<String value="true"/>"#),
        ("App::PropertyInteger", r#"<Integer value="1"/>"#),
        ("App::PropertyBool", r#"<Bool value="bad"/>"#),
        (
            "App::PropertyBool",
            r#"<Wrapper><Bool value="true"/></Wrapper>"#,
        ),
        (
            "App::PropertyBool",
            r#"<Bool value="false"/><Bool value="true"/>"#,
        ),
        ("App::PropertyBool", r#"<Bool value="1"/>"#),
        ("App::PropertyBool", r#"<Bool value="2"/>"#),
    ];
    for (object, name) in [
        ("AdditiveHelix", "LeftHanded"),
        ("AdditiveHelix", "Reversed"),
        ("AdditiveHelix", "AllowMultiFace"),
        ("SubtractiveHelix", "Outside"),
    ] {
        for (type_name, value) in malformed_booleans {
            let replacement =
                format!(r#"<Property name="{name}" type="{type_name}">{value}</Property>"#);
            let result = decode(&document(Some((object, name, &replacement))));
            assert_native(
                &result,
                object,
                if object == "AdditiveHelix" {
                    "PartDesign::AdditiveHelix"
                } else {
                    "PartDesign::SubtractiveHelix"
                },
            );
        }
    }

    let malformed_tolerance = [
        ("App::PropertyFloat", r#"<Float value="0.25"/>"#),
        ("App::PropertyFloatConstraint", r#"<Float value="bad"/>"#),
        (
            "App::PropertyFloatConstraint",
            r#"<Wrapper><Float value="0.25"/></Wrapper>"#,
        ),
        (
            "App::PropertyFloatConstraint",
            r#"<Float value="0.25"/><Float value="0.5"/>"#,
        ),
    ];
    for (type_name, value) in malformed_tolerance {
        let replacement =
            format!(r#"<Property name="Tolerance" type="{type_name}">{value}</Property>"#);
        let result = decode(&document(Some((
            "AdditiveHelix",
            "Tolerance",
            &replacement,
        ))));
        assert_native(&result, "AdditiveHelix", "PartDesign::AdditiveHelix");
    }
}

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
            .find(|feature| feature.name.as_deref() == Some(name))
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
        unreachable!()
    };
    let PrimitiveShape::Ellipsoid { radii, .. } = &ellipsoid.shape else {
        unreachable!()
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
        assert!(result.ir().design.parameters.iter().any(|parameter| parameter.owner == Some(cadmpeg_ir::design::parameter::ParameterOwner::Feature(feature(owner).id.clone())) && parameter.name.as_ref().is_some_and(|actual| actual.as_str() == name) && matches!(&parameter.value, Some(cadmpeg_ir::design::parameter::ParameterValue::Number(value)) if (value.get() - expected).abs() < 1e-12)), "{owner}.{name}");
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
            .find(|feature| feature.name.as_deref() == Some(name))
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
            .find(|feature| feature.name.as_deref() == Some("Revolution"))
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
