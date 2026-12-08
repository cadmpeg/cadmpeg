// SPDX-License-Identifier: Apache-2.0
//! Dress-up selections resolved against Body member states.

use crate::test_support::test_archive::{archive_entries, assert_valid_document};
use crate::FcstdCodec;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::dressup::FilletSet;
use cadmpeg_ir::design::refs::EntityRef;
use cadmpeg_ir::design::selection::{Anchor, Picks};
use cadmpeg_ir::{Codec, DecodeOptions};
use std::io::Cursor;

const MINIMAL_SOLID_BREP: &[u8] = b"CASCADE Topology V1, (c) Matra-Datavision
Locations 0
Curve2ds 2
1 0 0 1 0
1 1 0 -1 0
Curves 2
1 0 0 0 1 0 0
1 1 0 0 -1 0 0
Polygon3D 0
PolygonOnTriangulations 0
Surfaces 1
1 0 0 0 0 0 1 1 0 0 0 1 0
Triangulations 0
TShapes 8
Ve 0.001 0 0 0 0 0 1001000 *
Ve 0.001 1 0 0 0 0 1001000 *
Ed 0.001 1 1 0 1 1 0 0 1 2 1 1 0 0 1 0 1001000 +8 0 -7 0 *
Ed 0.001 1 1 0 1 2 0 0 1 2 2 1 0 0 1 0 1001000 +7 0 -8 0 *
Wi 1001000 +6 0 +5 0 *
Fa 0 0.001 1 0 1001000 +4 0 *
Sh 1001000 +3 0 *
So 1001000 +2 0 *
+1 0 *";

fn dressup_edge_selection(
    operation: &FeatureOperation,
) -> &cadmpeg_ir::design::selection::OrderedSelection {
    match operation {
        FeatureOperation::Fillet(fillet) => match &fillet.sets[0] {
            FilletSet::Edges { edges, .. } => edges,
            other => panic!("{other:?}"),
        },
        other => panic!("{other:?}"),
    }
}

fn first_resolved(operation: &FeatureOperation) -> Option<&[EntityRef]> {
    match operation {
        FeatureOperation::Fillet(fillet) => match &fillet.sets[0] {
            FilletSet::Edges { edges, .. } => {
                let Picks::Named(picks) = &edges.picks else {
                    panic!("named edges");
                };
                assert_eq!(picks.as_slice().len(), 1);
                picks.as_slice()[0].resolved.as_deref()
            }
            other => panic!("{other:?}"),
        },
        FeatureOperation::Chamfer(chamfer) => {
            let Picks::Named(picks) = &chamfer.sets[0].edges.picks else {
                panic!("named edges");
            };
            assert_eq!(picks.as_slice().len(), 1);
            picks.as_slice()[0].resolved.as_deref()
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn body_member_picks_resolve_in_pad_state_across_versions() {
    for (kind, parameter) in [("Fillet", "Radius"), ("Chamfer", "Size")] {
        let document = format!(
            r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="3">
 <Object type="PartDesign::Body" name="Body" id="1"/>
 <Object type="PartDesign::Pad" name="Pad" id="2"/>
 <Object type="PartDesign::{kind}" name="Fillet" id="3"/>
</Objects>
<ObjectData Count="3">
 <Object name="Body"><Properties Count="3">
  <Property name="Group" type="App::PropertyLinkList"><LinkList count="2"><Link value="Pad"/><Link value="Fillet"/></LinkList></Property>
  <Property name="Tip" type="App::PropertyLink"><Link value="Fillet"/></Property>
  <Property name="Shape" type="Part::PropertyPartShape"><Part file="Body.Shape.brp"/></Property>
 </Properties></Object>
 <Object name="Pad"><Properties Count="2">
  <Property name="BaseFeature" type="App::PropertyLink"><Link value=""/></Property>
  <Property name="Shape" type="Part::PropertyPartShape"><Part file="Pad.Shape.brp"/></Property>
 </Properties></Object>
 <Object name="Fillet"><Properties Count="4">
  <Property name="BaseFeature" type="App::PropertyLink"><Link value="Pad"/></Property>
  <Property name="Base" type="App::PropertyLinkSub"><LinkSub value="Pad" count="1"><Sub value="Edge2"/></LinkSub></Property>
  <Property name="{parameter}" type="App::PropertyLength"><Float value="1"/></Property>
  <Property name="Shape" type="Part::PropertyPartShape"><Part file="Fillet.Shape.brp"/></Property>
 </Properties></Object>
</ObjectData></Document>"#
        );
        for version_attr in ["", r#"ProgramVersion="1.0.2" "#, r#"ProgramVersion="1.1" "#] {
            let xml = document.replace("<Document ", &format!("<Document {version_attr}"));
            let bytes = archive_entries(&[
                ("Document.xml", xml.as_bytes()),
                ("Pad.Shape.brp", MINIMAL_SOLID_BREP),
                ("Fillet.Shape.brp", MINIMAL_SOLID_BREP),
                ("Body.Shape.brp", MINIMAL_SOLID_BREP),
            ]);
            let result = FcstdCodec
                .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
                .unwrap();
            let ir = result.ir();
            let feature = ir
                .design
                .features
                .iter()
                .find(|feature| {
                    feature
                        .native_ref
                        .as_ref()
                        .map(cadmpeg_ir::ids::Identity::as_str)
                        == Some("fcstd:native:object#Fillet")
                })
                .unwrap();
            let resolved = first_resolved(&feature.definition.operation).unwrap();
            assert_eq!(resolved.len(), 1);
            let EntityRef::Edge(edge) = &resolved[0] else {
                panic!("edge");
            };
            let pad = ir
                .design
                .features
                .iter()
                .find(|feature| {
                    feature
                        .native_ref
                        .as_ref()
                        .map(cadmpeg_ir::ids::Identity::as_str)
                        == Some("fcstd:native:object#Pad")
                })
                .unwrap();
            let evaluation = ir
                .design
                .evaluations
                .iter()
                .find(|evaluation| {
                    evaluation.of
                        == cadmpeg_ir::design::refs::Evaluated::State(
                            cadmpeg_ir::design::refs::Position::After(
                                cadmpeg_ir::design::refs::Member::Feature(pad.id.clone()),
                            ),
                        )
                })
                .unwrap();
            let state = ir
                .resolved_evaluation_state(
                    &evaluation.id,
                    &cadmpeg_core::decode::ResourceLimits::default(),
                )
                .unwrap();
            assert!(state.records().edges.iter().any(|item| &item.id == edge));
            assert!(!ir.geometry.edges.iter().any(|item| &item.id == edge));
            let current = &ir.design.scopes[0].current;
            assert_eq!(current.len(), 1);
            assert_eq!(current[0].bodies.len(), 1);
            assert!(ir
                .geometry
                .bodies
                .iter()
                .any(|body| body.id == current[0].bodies[0]));
            assert_valid_document(ir);
            if version_attr.is_empty() {
                for remove_state in [false, true] {
                    let mut invalid = ir.clone();
                    if remove_state {
                        invalid
                            .design
                            .evaluations
                            .retain(|item| item.id != evaluation.id);
                    } else {
                        invalid
                            .design
                            .evaluations
                            .iter_mut()
                            .find(|item| item.id == evaluation.id)
                            .unwrap()
                            .of = cadmpeg_ir::design::refs::Evaluated::State(
                            cadmpeg_ir::design::refs::Position::After(
                                cadmpeg_ir::design::refs::Member::Feature(feature.id.clone()),
                            ),
                        );
                    }
                    let findings = cadmpeg_ir::validate_neutral(&invalid).unwrap().findings;
                    assert!(findings.iter().any(|finding| {
                        finding.entity.as_deref() == Some(feature.id.as_str())
                            && matches!(
                                finding.rule.as_str(),
                                "design.resolved-without-stored-state"
                                    | "design.pick-resolved-entity-not-record-anchored"
                            )
                    }));
                }
            }
        }
    }
}

#[test]
fn rolled_back_tip_resolves_dress_up_picks_in_current_state() {
    for body_has_shape in [true, false] {
        let body_shape_prop = if body_has_shape {
            r#"<Property name="Shape" type="Part::PropertyPartShape"><Part file="Body.Shape.brp"/></Property>"#
        } else {
            ""
        };
        let prop_count = if body_has_shape { 3 } else { 2 };
        let document = format!(
            r#"<Document SchemaVersion="4" ProgramVersion="1.1" FileVersion="1">
<Objects Count="3">
 <Object type="PartDesign::Body" name="Body" id="1"/>
 <Object type="PartDesign::Pad" name="Pad" id="2"/>
 <Object type="PartDesign::Fillet" name="Fillet" id="3"/>
</Objects>
<ObjectData Count="3">
 <Object name="Body"><Properties Count="{prop_count}">
  <Property name="Group" type="App::PropertyLinkList"><LinkList count="2"><Link value="Pad"/><Link value="Fillet"/></LinkList></Property>
  <Property name="Tip" type="App::PropertyLink"><Link value="Pad"/></Property>
  {body_shape_prop}
 </Properties></Object>
 <Object name="Pad"><Properties Count="2">
  <Property name="BaseFeature" type="App::PropertyLink"><Link value=""/></Property>
  <Property name="Shape" type="Part::PropertyPartShape"><Part file="Pad.Shape.brp"/></Property>
 </Properties></Object>
 <Object name="Fillet"><Properties Count="4">
  <Property name="BaseFeature" type="App::PropertyLink"><Link value="Pad"/></Property>
  <Property name="Base" type="App::PropertyLinkSub"><LinkSub value="Pad" count="1"><Sub value="Edge2"/></LinkSub></Property>
  <Property name="Radius" type="App::PropertyLength"><Float value="1"/></Property>
  <Property name="Shape" type="Part::PropertyPartShape"><Part file="Fillet.Shape.brp"/></Property>
 </Properties></Object>
</ObjectData></Document>"#
        );
        let mut entries: Vec<(&str, &[u8])> = vec![
            ("Document.xml", document.as_bytes()),
            ("Pad.Shape.brp", MINIMAL_SOLID_BREP),
            ("Fillet.Shape.brp", MINIMAL_SOLID_BREP),
        ];
        if body_has_shape {
            entries.push(("Body.Shape.brp", MINIMAL_SOLID_BREP));
        }
        let bytes = archive_entries(&entries);
        let result = FcstdCodec
            .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
            .unwrap();
        let ir = result.ir();
        assert_valid_document(ir);
        let feature = ir
            .design
            .features
            .iter()
            .find(|feature| {
                feature
                    .native_ref
                    .as_ref()
                    .map(cadmpeg_ir::ids::Identity::as_str)
                    == Some("fcstd:native:object#Fillet")
            })
            .unwrap();
        let resolved = first_resolved(&feature.definition.operation).unwrap();
        let [EntityRef::Edge(edge)] = resolved else {
            panic!("expected single resolved edge, got {resolved:?}");
        };
        assert!(ir.geometry.edges.iter().any(|item| &item.id == edge));
    }
}

#[test]
fn intervening_stateless_member_leaves_dress_up_picks_unresolved_and_valid() {
    let document = r#"<Document SchemaVersion="4" ProgramVersion="1.1" FileVersion="1">
<Objects Count="4">
 <Object type="PartDesign::Body" name="Body" id="1"/>
 <Object type="PartDesign::Pad" name="Pad" id="2"/>
 <Object type="Sketcher::SketchObject" name="ExtraSketch" id="3"/>
 <Object type="PartDesign::Fillet" name="Fillet" id="4"/>
</Objects>
<ObjectData Count="4">
 <Object name="Body"><Properties Count="3">
  <Property name="Group" type="App::PropertyLinkList"><LinkList count="3"><Link value="Pad"/><Link value="ExtraSketch"/><Link value="Fillet"/></LinkList></Property>
  <Property name="Tip" type="App::PropertyLink"><Link value="Fillet"/></Property>
  <Property name="Shape" type="Part::PropertyPartShape"><Part file="Body.Shape.brp"/></Property>
 </Properties></Object>
 <Object name="Pad"><Properties Count="2">
  <Property name="BaseFeature" type="App::PropertyLink"><Link value=""/></Property>
  <Property name="Shape" type="Part::PropertyPartShape"><Part file="Pad.Shape.brp"/></Property>
 </Properties></Object>
 <Object name="ExtraSketch"><Properties Count="0"/></Object>
 <Object name="Fillet"><Properties Count="4">
  <Property name="BaseFeature" type="App::PropertyLink"><Link value="Pad"/></Property>
  <Property name="Base" type="App::PropertyLinkSub"><LinkSub value="Pad" count="1"><Sub value="Edge2"/></LinkSub></Property>
  <Property name="Radius" type="App::PropertyLength"><Float value="1"/></Property>
  <Property name="Shape" type="Part::PropertyPartShape"><Part file="Fillet.Shape.brp"/></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let bytes = archive_entries(&[
        ("Document.xml", document.as_bytes()),
        ("Pad.Shape.brp", MINIMAL_SOLID_BREP),
        ("Fillet.Shape.brp", MINIMAL_SOLID_BREP),
        ("Body.Shape.brp", MINIMAL_SOLID_BREP),
    ]);
    let result = FcstdCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap();
    let ir = result.ir();
    assert_valid_document(ir);
    let feature = ir
        .design
        .features
        .iter()
        .find(|feature| {
            feature
                .native_ref
                .as_ref()
                .map(cadmpeg_ir::ids::Identity::as_str)
                == Some("fcstd:native:object#Fillet")
        })
        .unwrap();
    let edges = dressup_edge_selection(&feature.definition.operation);
    assert_eq!(edges.at, Anchor::Input);
    assert!(first_resolved(&feature.definition.operation).is_none());
}
