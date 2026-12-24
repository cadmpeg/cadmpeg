// SPDX-License-Identifier: Apache-2.0
//! Dress-up selections resolved against Body member states.

use crate::test_support::test_archive::{archive_entries, assert_valid_document, decode_entries};
use crate::FcstdCodec;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::dressup::FilletSet;
use cadmpeg_ir::design::refs::EntityRef;
use cadmpeg_ir::design::selection::{Anchor, Picks};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::units::FinitePoint3;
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

/// A Body whose dress-up `Fillet` of type `kind` selects one edge of its Pad.
fn dressed_pad(kind: &str, parameter: &str) -> String {
    format!(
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
    )
}

fn dressed_pad_archive(document: &str) -> Vec<u8> {
    archive_entries(&[
        ("Document.xml", document.as_bytes()),
        ("Pad.Shape.brp", MINIMAL_SOLID_BREP),
        ("Fillet.Shape.brp", MINIMAL_SOLID_BREP),
        ("Body.Shape.brp", MINIMAL_SOLID_BREP),
    ])
}

#[test]
fn a_dressup_selection_names_a_stored_property() {
    let bytes = dressed_pad_archive(&dressed_pad("Fillet", "Radius"));
    let decoded = crate::test_support::decode_without_native(&bytes);
    let ir = decoded.ir();
    assert_valid_document(ir);
    let stored = crate::test_support::stored_properties(ir);
    let fillet = ir
        .design
        .features
        .iter()
        .find(|feature| crate::test_support::of_object(feature, "Fillet"))
        .expect("fillet");
    let names = dressup_edge_selection(&fillet.definition.operation)
        .native
        .as_ref()
        .expect("the selection names its property");
    assert_eq!(names.as_slice(), ["fcstd:native:property#Fillet:Base"]);
    assert!(stored.contains(&names.as_slice()[0]));
}

#[test]
fn body_member_picks_resolve_in_pad_state_across_versions() {
    for (kind, parameter) in [("Fillet", "Radius"), ("Chamfer", "Size")] {
        let document = dressed_pad(kind, parameter);
        for version_attr in ["", r#"ProgramVersion="1.0.2" "#, r#"ProgramVersion="1.1" "#] {
            let xml = document.replace("<Document ", &format!("<Document {version_attr}"));
            let bytes = dressed_pad_archive(&xml);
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

const STATELESS_MEMBER_DOCUMENT: &str = r#"<Document SchemaVersion="4" ProgramVersion="1.1" FileVersion="1">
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

/// The Fillet of `STATELESS_MEMBER_DOCUMENT`, where each stored shape is `brep`.
fn witnessed_edge(brep: &[u8]) -> cadmpeg_ir::design::selection::Witness {
    let result = decode_entries(&[
        ("Document.xml", STATELESS_MEMBER_DOCUMENT.as_bytes()),
        ("Pad.Shape.brp", brep),
        ("Fillet.Shape.brp", brep),
        ("Body.Shape.brp", brep),
    ])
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
    let Picks::Named(picks) = &edges.picks else {
        panic!("named edges");
    };
    picks.as_slice()[0]
        .witness
        .clone()
        .expect("fallback witness geometry when no stored state enters the dress-up")
}

#[test]
fn intervening_stateless_member_leaves_dress_up_picks_unresolved_and_valid() {
    let witness = witnessed_edge(MINIMAL_SOLID_BREP);
    assert!(witness.endpoints.is_some());
    assert!(witness.point.is_some());
    assert!(witness.direction.is_some());
}

#[test]
fn the_witness_of_a_placed_edge_is_where_its_location_puts_it() {
    // A quarter turn about Z, then 5 up, on the shell of the solid.
    let brep = std::str::from_utf8(MINIMAL_SOLID_BREP)
        .unwrap()
        .replace("Locations 0", "Locations 1\n1\n0 -1 0 0\n1 0 0 0\n0 0 1 5")
        .replace("So 1001000 +2 0 *", "So 1001000 +2 1 *");
    let unplaced = witnessed_edge(MINIMAL_SOLID_BREP);
    let placed = witnessed_edge(brep.as_bytes());
    let turned = |vector: Vector3| Vector3::new(-vector.y, vector.x, vector.z);
    let moved = |point: Point3| Point3::new(-point.y, point.x, point.z + 5.0);
    assert_eq!(
        placed.direction.map(Vector3::from),
        unplaced.direction.map(|axis| turned(axis.into()))
    );
    assert!(placed.direction.is_some());
    assert_eq!(
        placed.point.map(FinitePoint3::get),
        unplaced.point.map(|point| moved(point.get()))
    );
    assert_eq!(
        placed.endpoints.map(|ends| ends.map(FinitePoint3::get)),
        unplaced
            .endpoints
            .map(|ends| ends.map(|end| moved(end.get())))
    );
}

#[test]
fn the_witness_of_a_picked_arc_is_the_middle_of_the_arc() {
    // The picked edge is the quarter of the unit circle from 90 to 180 degrees.
    let brep = std::str::from_utf8(MINIMAL_SOLID_BREP)
        .unwrap()
        .replace(
            "1 0 0 1 0\n1 1 0 -1 0\n",
            "1 -1 0 0.7071067811865476 0.7071067811865476\n2 0 0 1 0 0 1 1\n",
        )
        .replace(
            "1 0 0 0 1 0 0\n1 1 0 0 -1 0 0\n",
            "1 -1 0 0 0.7071067811865476 0.7071067811865476 0\n2 0 0 0 0 0 1 1 0 0 0 1 0 1\n",
        )
        .replace("Ve 0.001 0 0 0", "Ve 0.001 -1 0 0")
        .replace("Ve 0.001 1 0 0", "Ve 0.001 0 1 0")
        .replace(
            "1 1 0 0 1 2 1 1 0 0 1 0",
            "1 1 0 0 1.4142135623730951 2 1 1 0 0 1.4142135623730951 0",
        )
        .replace(
            "1 2 0 0 1 2 2 1 0 0 1 0",
            "1 2 0 1.5707963267948966 3.141592653589793 2 2 1 0 1.5707963267948966 3.141592653589793 0",
        );
    let witness = witnessed_edge(brep.as_bytes());
    let half = std::f64::consts::FRAC_1_SQRT_2;
    let near = |actual: [f64; 3], expected: [f64; 3]| {
        actual
            .into_iter()
            .zip(expected)
            .all(|(actual, expected)| (actual - expected).abs() < 1e-12)
    };
    let point = witness.point.expect("point").get();
    assert!(near([point.x, point.y, point.z], [-half, half, 0.0]));
    let direction = Vector3::from(witness.direction.expect("direction"));
    assert!(near(
        [direction.x, direction.y, direction.z],
        [-half, -half, 0.0]
    ));
}

#[test]
fn body_pipe_spine_and_to_face_limit_resolve_in_entering_state() {
    use cadmpeg_ir::design::ops::shared::{Limit, Span};
    use cadmpeg_ir::design::selection::PickTarget;
    let document = r#"<Document SchemaVersion="4" ProgramVersion="1.1" FileVersion="1">
<Objects Count="5">
 <Object type="PartDesign::Body" name="Body" id="1"/>
 <Object type="Sketcher::SketchObject" name="Profile" id="2"/>
 <Object type="PartDesign::Pad" name="Pad" id="3"/>
 <Object type="PartDesign::SubtractivePipe" name="Pipe" id="4"/>
 <Object type="PartDesign::Pocket" name="Pocket" id="5"/>
</Objects>
<ObjectData Count="5">
 <Object name="Body"><Properties Count="3">
  <Property name="Group" type="App::PropertyLinkList"><LinkList count="4"><Link value="Profile"/><Link value="Pad"/><Link value="Pipe"/><Link value="Pocket"/></LinkList></Property>
  <Property name="Tip" type="App::PropertyLink"><Link value="Pocket"/></Property>
  <Property name="Shape" type="Part::PropertyPartShape"><Part file="Body.Shape.brp"/></Property>
 </Properties></Object>
 <Object name="Profile"><Properties Count="0"/></Object>
 <Object name="Pad"><Properties Count="2">
  <Property name="BaseFeature" type="App::PropertyLink"><Link value=""/></Property>
  <Property name="Shape" type="Part::PropertyPartShape"><Part file="Pad.Shape.brp"/></Property>
 </Properties></Object>
 <Object name="Pipe"><Properties Count="5">
  <Property name="BaseFeature" type="App::PropertyLink"><Link value="Pad"/></Property>
  <Property name="Profile" type="App::PropertyLinkSub"><LinkSub value="Profile" count="0"/></Property>
  <Property name="Spine" type="App::PropertyLinkSub"><LinkSub value="Pad" count="1"><Sub value="Edge2"/></LinkSub></Property>
  <Property name="Mode" type="App::PropertyEnumeration"><Integer value="0"/></Property>
  <Property name="Shape" type="Part::PropertyPartShape"><Part file="Pipe.Shape.brp"/></Property>
 </Properties></Object>
 <Object name="Pocket"><Properties Count="6">
  <Property name="BaseFeature" type="App::PropertyLink"><Link value="Pipe"/></Property>
  <Property name="Profile" type="App::PropertyLinkSub"><LinkSub value="Profile" count="0"/></Property>
  <Property name="Type" type="App::PropertyEnumeration"><Integer value="3"/></Property>
  <Property name="UpToFace" type="App::PropertyLinkSub"><LinkSub value="Pipe" count="1"><Sub value="Face1"/></LinkSub></Property>
  <Property name="Direction" type="App::PropertyVector"><PropertyVector valueX="0" valueY="0" valueZ="-1"/></Property>
  <Property name="UseCustomVector" type="App::PropertyBool"><Bool value="true"/></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let result = decode_entries(&[
        ("Document.xml", document.as_bytes()),
        ("Pad.Shape.brp", MINIMAL_SOLID_BREP),
        ("Pipe.Shape.brp", MINIMAL_SOLID_BREP),
        ("Body.Shape.brp", MINIMAL_SOLID_BREP),
    ])
    .unwrap();
    let ir = result.ir();
    assert_valid_document(ir);
    let pipe = ir
        .design
        .features
        .iter()
        .find(|f| f.id.as_str() == "fcstd:design:feature#Pipe")
        .unwrap();
    let FeatureOperation::Sweep(sweep) = &pipe.definition.operation else {
        panic!("expected sweep, got {:?}", pipe.definition.operation);
    };
    let Picks::Named(path_picks) = &sweep.path.picks else {
        panic!("expected named path picks");
    };
    assert!(matches!(
        path_picks.as_slice()[0].resolved.as_deref(),
        Some([EntityRef::Edge(_)])
    ));
    let pocket = ir
        .design
        .features
        .iter()
        .find(|f| f.id.as_str() == "fcstd:design:feature#Pocket")
        .unwrap();
    let FeatureOperation::Extrude(extrude) = &pocket.definition.operation else {
        panic!("expected extrude, got {:?}", pocket.definition.operation);
    };
    let Some(Span::Between { end, .. }) = &extrude.span else {
        panic!("expected between span");
    };
    let Limit::ToGeometry { target, .. } = end.as_ref() else {
        panic!("expected ToGeometry limit");
    };
    let Picks::Named(face_picks) = &target.picks else {
        panic!("expected named UpToFace picks");
    };
    assert!(matches!(
        face_picks.as_slice()[0].target,
        PickTarget::Native { .. }
    ));
    assert!(matches!(
        face_picks.as_slice()[0].resolved.as_deref(),
        Some([EntityRef::Face(_)])
    ));
}

#[test]
fn same_body_draft_neutral_datum_is_stated_and_resolved() {
    use cadmpeg_ir::design::construction::InputReference;
    use cadmpeg_ir::design::selection::PickTarget;
    let document = r#"<Document SchemaVersion="4" ProgramVersion="1.1" FileVersion="1">
<Objects Count="4">
 <Object type="PartDesign::Body" name="Body" id="1"/>
 <Object type="PartDesign::Plane" name="DatumPlane" id="2"/>
 <Object type="PartDesign::Pad" name="Pad" id="3"/>
 <Object type="PartDesign::Draft" name="Draft" id="4"/>
</Objects>
<ObjectData Count="4">
 <Object name="Body"><Properties Count="3">
  <Property name="Group" type="App::PropertyLinkList"><LinkList count="3"><Link value="DatumPlane"/><Link value="Pad"/><Link value="Draft"/></LinkList></Property>
  <Property name="Tip" type="App::PropertyLink"><Link value="Draft"/></Property>
  <Property name="Shape" type="Part::PropertyPartShape"><Part file="Body.Shape.brp"/></Property>
 </Properties></Object>
 <Object name="DatumPlane"><Properties Count="1">
  <Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="5" Q0="0" Q1="0" Q2="0" Q3="1"/></Property>
 </Properties></Object>
 <Object name="Pad"><Properties Count="2">
  <Property name="BaseFeature" type="App::PropertyLink"><Link value=""/></Property>
  <Property name="Shape" type="Part::PropertyPartShape"><Part file="Pad.Shape.brp"/></Property>
 </Properties></Object>
 <Object name="Draft"><Properties Count="5">
  <Property name="BaseFeature" type="App::PropertyLink"><Link value="Pad"/></Property>
  <Property name="Base" type="App::PropertyLinkSub"><LinkSub value="Pad" count="1"><Sub value="Face1"/></LinkSub></Property>
  <Property name="NeutralPlane" type="App::PropertyLinkSub"><LinkSub value="DatumPlane" count="1"><Sub value=""/></LinkSub></Property>
  <Property name="Angle" type="App::PropertyAngle"><Float value="5"/></Property>
  <Property name="Shape" type="Part::PropertyPartShape"><Part file="Draft.Shape.brp"/></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let result = decode_entries(&[
        ("Document.xml", document.as_bytes()),
        ("Pad.Shape.brp", MINIMAL_SOLID_BREP),
        ("Draft.Shape.brp", MINIMAL_SOLID_BREP),
        ("Body.Shape.brp", MINIMAL_SOLID_BREP),
    ])
    .unwrap();
    let ir = result.ir();
    assert_valid_document(ir);
    let draft_feature = ir
        .design
        .features
        .iter()
        .find(|f| f.id.as_str() == "fcstd:design:feature#Draft")
        .unwrap();
    let FeatureOperation::Draft(draft) = &draft_feature.definition.operation else {
        panic!("expected draft");
    };
    let neutral = draft.neutral.as_ref().expect("neutral plane");
    let plane = neutral.resolved.as_ref().expect("resolved neutral plane");
    assert!((plane.origin.get().z - 5.0).abs() < 1.0e-12);
    assert!((plane.normal.as_raw().z - 1.0).abs() < 1.0e-12);
    let Some(InputReference::Picks(selection)) = &neutral.inputs[0].reference else {
        panic!("expected picks reference");
    };
    let Picks::Named(picks) = &selection.picks else {
        panic!("expected named datum pick");
    };
    assert!(matches!(
        &picks.as_slice()[0].target,
        PickTarget::Datum { feature, part: None } if feature.as_str() == "fcstd:design:feature#DatumPlane"
    ));
}

/// A Body whose `AttachedSketch` lies on a face of its Pad.
const ATTACHED_SKETCH_DOCUMENT: &str = r#"<Document SchemaVersion="4" ProgramVersion="1.1" FileVersion="1">
<Objects Count="4">
 <Object type="PartDesign::Body" name="Body" id="1"/>
 <Object type="PartDesign::Pad" name="Pad" id="2"/>
 <Object type="Sketcher::SketchObject" name="AttachedSketch" id="3"/>
 <Object type="PartDesign::Fillet" name="Fillet" id="4"/>
</Objects>
<ObjectData Count="4">
 <Object name="Body"><Properties Count="3">
  <Property name="Group" type="App::PropertyLinkList"><LinkList count="3"><Link value="Pad"/><Link value="AttachedSketch"/><Link value="Fillet"/></LinkList></Property>
  <Property name="Tip" type="App::PropertyLink"><Link value="Fillet"/></Property>
  <Property name="Shape" type="Part::PropertyPartShape"><Part file="Body.Shape.brp"/></Property>
 </Properties></Object>
 <Object name="Pad"><Properties Count="2">
  <Property name="BaseFeature" type="App::PropertyLink"><Link value=""/></Property>
  <Property name="Shape" type="Part::PropertyPartShape"><Part file="Pad.Shape.brp"/></Property>
 </Properties></Object>
 <Object name="AttachedSketch"><Properties Count="2">
  <Property name="MapMode" type="App::PropertyEnumeration"><Integer value="5"/></Property>
  <Property name="AttachmentSupport" type="App::PropertyLinkSubList"><LinkSubList count="1"><Link obj="Pad" sub="Face1"/></LinkSubList></Property>
 </Properties></Object>
 <Object name="Fillet"><Properties Count="4">
  <Property name="BaseFeature" type="App::PropertyLink"><Link value="Pad"/></Property>
  <Property name="Base" type="App::PropertyLinkSub"><LinkSub value="Pad" count="1"><Sub value="Edge2"/></LinkSub></Property>
  <Property name="Radius" type="App::PropertyLength"><Float value="1"/></Property>
  <Property name="Shape" type="Part::PropertyPartShape"><Part file="Fillet.Shape.brp"/></Property>
 </Properties></Object>
</ObjectData></Document>"#;

/// The face that the attachment of `AttachedSketch` resolves to.
fn attachment_face(ir: &cadmpeg_ir::CadIr) -> &cadmpeg_ir::ids::FaceId {
    use cadmpeg_ir::design::construction::InputReference;
    use cadmpeg_ir::design::ops::sketch::SketchPlane;
    let sketch = ir
        .design
        .sketches
        .iter()
        .find(|s| s.id.as_str() == "fcstd:design:sketch#AttachedSketch")
        .unwrap();
    let SketchPlane::Placed(plane) = &sketch.plane else {
        panic!("expected placed sketch plane");
    };
    let Some(InputReference::Picks(selection)) = &plane.inputs[0].reference else {
        panic!("expected attachment picks");
    };
    let Picks::Named(picks) = &selection.picks else {
        panic!("expected named attachment picks");
    };
    let Some([EntityRef::Face(face)]) = picks.as_slice()[0].resolved.as_deref() else {
        panic!("{:?}", picks.as_slice()[0].resolved);
    };
    face
}

#[test]
fn sketch_attached_to_body_member_face_resolves_in_entering_state() {
    let result = decode_entries(&[
        ("Document.xml", ATTACHED_SKETCH_DOCUMENT.as_bytes()),
        ("Pad.Shape.brp", MINIMAL_SOLID_BREP),
        ("Fillet.Shape.brp", MINIMAL_SOLID_BREP),
        ("Body.Shape.brp", MINIMAL_SOLID_BREP),
    ])
    .unwrap();
    assert_valid_document(result.ir());
    attachment_face(result.ir());
}

/// The extrusion of a line has no solved cache. Its face in the shape of the
/// Tip is still the face of the current state.
#[test]
fn a_tip_pick_on_an_extruded_face_resolves_in_the_current_state() {
    let document = ATTACHED_SKETCH_DOCUMENT.replace(
        r#"type="App::PropertyLink"><Link value="Fillet"/>"#,
        r#"type="App::PropertyLink"><Link value="Pad"/>"#,
    );
    let plane = "\n1 0 0 0 0 0 1 1 0 0 0 1 0\n";
    let extruded = "\n6 0 1 0\n1 0 0 0 1 0 0\n";
    let brep = std::str::from_utf8(MINIMAL_SOLID_BREP)
        .unwrap()
        .replace(plane, extruded);
    let result = decode_entries(&[
        ("Document.xml", document.as_bytes()),
        ("Pad.Shape.brp", brep.as_bytes()),
        ("Fillet.Shape.brp", brep.as_bytes()),
        ("Body.Shape.brp", brep.as_bytes()),
    ])
    .unwrap();
    let ir = result.ir();
    let picked = attachment_face(ir);
    let face = ir
        .geometry
        .faces
        .iter()
        .find(|face| &face.id == picked)
        .expect("a face of the current state");
    let surface = ir
        .geometry
        .surfaces
        .iter()
        .find(|surface| surface.id == face.surface)
        .unwrap();
    assert!(surface.geometry.procedural_construction().is_some());
    assert_eq!(surface.geometry.solved(), None);
}

#[test]
fn pattern_references_state_origin_datum_part_and_body_face() {
    use cadmpeg_ir::design::construction::InputReference;
    use cadmpeg_ir::design::ops::shared::PatternLayout;
    use cadmpeg_ir::design::selection::{DatumPart, PickTarget, PrincipalEntity};
    let document = r#"<Document SchemaVersion="4" ProgramVersion="1.1" FileVersion="1">
<Objects Count="10">
 <Object type="PartDesign::Body" name="Body" id="1"/>
 <Object type="App::Origin" name="Origin" id="2"/>
 <Object type="App::Plane" name="YZ_Plane" id="3"/>
 <Object type="App::Line" name="Z_Axis" id="4"/>
 <Object type="PartDesign::CoordinateSystem" name="LCS" id="5"/>
 <Object type="PartDesign::Pad" name="Pad" id="6"/>
 <Object type="PartDesign::Mirrored" name="MirrorFace" id="7"/>
 <Object type="PartDesign::LinearPattern" name="LinearCS" id="8"/>
 <Object type="PartDesign::PolarPattern" name="PolarOrigin" id="9"/>
 <Object type="PartDesign::Mirrored" name="MirrorOrigin" id="10"/>
</Objects>
<ObjectData Count="10">
 <Object name="Body"><Properties Count="4">
  <Property name="Origin" type="App::PropertyLink"><Link value="Origin"/></Property>
  <Property name="Group" type="App::PropertyLinkList"><LinkList count="6"><Link value="LCS"/><Link value="Pad"/><Link value="MirrorFace"/><Link value="LinearCS"/><Link value="PolarOrigin"/><Link value="MirrorOrigin"/></LinkList></Property>
  <Property name="Tip" type="App::PropertyLink"><Link value="MirrorOrigin"/></Property>
  <Property name="Shape" type="Part::PropertyPartShape"><Part file="Body.Shape.brp"/></Property>
 </Properties></Object>
 <Object name="Origin"><Properties Count="1">
  <Property name="OriginFeatures" type="App::PropertyLinkList"><LinkList count="2"><Link value="YZ_Plane"/><Link value="Z_Axis"/></LinkList></Property>
 </Properties></Object>
 <Object name="YZ_Plane"><Properties Count="2">
  <Property name="Role" type="App::PropertyString"><String value="YZ_Plane"/></Property>
  <Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="0" Q0="0.5" Q1="0.5" Q2="0.5" Q3="0.5"/></Property>
 </Properties></Object>
 <Object name="Z_Axis"><Properties Count="2">
  <Property name="Role" type="App::PropertyString"><String value="Z_Axis"/></Property>
  <Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="0" Q0="0" Q1="-0.7071067811865476" Q2="0" Q3="0.7071067811865476"/></Property>
 </Properties></Object>
 <Object name="LCS"><Properties Count="1">
  <Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property>
 </Properties></Object>
 <Object name="Pad"><Properties Count="2">
  <Property name="BaseFeature" type="App::PropertyLink"><Link value=""/></Property>
  <Property name="Shape" type="Part::PropertyPartShape"><Part file="Pad.Shape.brp"/></Property>
 </Properties></Object>
 <Object name="MirrorFace"><Properties Count="4">
  <Property name="BaseFeature" type="App::PropertyLink"><Link value="Pad"/></Property>
  <Property name="Originals" type="App::PropertyLinkList"><LinkList count="1"><Link value="Pad"/></LinkList></Property>
  <Property name="MirrorPlane" type="App::PropertyLinkSub"><LinkSub value="Pad" count="1"><Sub value="Face1"/></LinkSub></Property>
  <Property name="Shape" type="Part::PropertyPartShape"><Part file="MirrorFace.Shape.brp"/></Property>
 </Properties></Object>
 <Object name="LinearCS"><Properties Count="6">
  <Property name="BaseFeature" type="App::PropertyLink"><Link value="MirrorFace"/></Property>
  <Property name="Originals" type="App::PropertyLinkList"><LinkList count="1"><Link value="Pad"/></LinkList></Property>
  <Property name="Direction" type="App::PropertyLinkSub"><LinkSub value="LCS" count="1"><Sub value="X_Axis"/></LinkSub></Property>
  <Property name="Length" type="App::PropertyLength"><Float value="10"/></Property>
  <Property name="Occurrences" type="App::PropertyInteger"><Integer value="2"/></Property>
  <Property name="Shape" type="Part::PropertyPartShape"><Part file="LinearCS.Shape.brp"/></Property>
 </Properties></Object>
 <Object name="PolarOrigin"><Properties Count="6">
  <Property name="BaseFeature" type="App::PropertyLink"><Link value="LinearCS"/></Property>
  <Property name="Originals" type="App::PropertyLinkList"><LinkList count="1"><Link value="Pad"/></LinkList></Property>
  <Property name="Axis" type="App::PropertyLinkSub"><LinkSub value="Z_Axis" count="1"><Sub value=""/></LinkSub></Property>
  <Property name="Angle" type="App::PropertyAngle"><Float value="180"/></Property>
  <Property name="Occurrences" type="App::PropertyInteger"><Integer value="2"/></Property>
  <Property name="Shape" type="Part::PropertyPartShape"><Part file="PolarOrigin.Shape.brp"/></Property>
 </Properties></Object>
 <Object name="MirrorOrigin"><Properties Count="4">
  <Property name="BaseFeature" type="App::PropertyLink"><Link value="PolarOrigin"/></Property>
  <Property name="Originals" type="App::PropertyLinkList"><LinkList count="1"><Link value="Pad"/></LinkList></Property>
  <Property name="MirrorPlane" type="App::PropertyLinkSub"><LinkSub value="YZ_Plane" count="1"><Sub value=""/></LinkSub></Property>
  <Property name="Shape" type="Part::PropertyPartShape"><Part file="MirrorOrigin.Shape.brp"/></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let result = decode_entries(&[
        ("Document.xml", document.as_bytes()),
        ("Pad.Shape.brp", MINIMAL_SOLID_BREP),
        ("MirrorFace.Shape.brp", MINIMAL_SOLID_BREP),
        ("LinearCS.Shape.brp", MINIMAL_SOLID_BREP),
        ("PolarOrigin.Shape.brp", MINIMAL_SOLID_BREP),
        ("MirrorOrigin.Shape.brp", MINIMAL_SOLID_BREP),
        ("Body.Shape.brp", MINIMAL_SOLID_BREP),
    ])
    .unwrap();
    let ir = result.ir();
    assert_valid_document(ir);
    let pattern_op = |name: &str| {
        let feature = ir
            .design
            .features
            .iter()
            .find(|f| f.id.as_str() == format!("fcstd:design:feature#{name}"))
            .unwrap();
        let FeatureOperation::Pattern(pattern) = &feature.definition.operation else {
            panic!("{name}: expected pattern");
        };
        pattern
    };
    let PatternLayout::Mirror(mirror_face) = &pattern_op("MirrorFace").layout else {
        panic!("expected mirror");
    };
    let Some(InputReference::Picks(selection)) = &mirror_face.plane.inputs[0].reference else {
        panic!("expected picks");
    };
    let Picks::Named(picks) = &selection.picks else {
        panic!("expected named face pick");
    };
    assert!(matches!(
        picks.as_slice()[0].resolved.as_deref(),
        Some([EntityRef::Face(_)])
    ));

    let PatternLayout::Linear(linear) = &pattern_op("LinearCS").layout else {
        panic!("expected linear");
    };
    let Some(InputReference::Picks(selection)) = &linear.first.direction.inputs[0].reference else {
        panic!("expected picks");
    };
    let Picks::Named(picks) = &selection.picks else {
        panic!("expected named datum part pick");
    };
    assert!(matches!(
        &picks.as_slice()[0].target,
        PickTarget::Datum {
            feature,
            part: Some(DatumPart::Principal(PrincipalEntity::XAxis)),
        } if feature.as_str() == "fcstd:design:feature#LCS"
    ));

    let PatternLayout::Circular(polar) = &pattern_op("PolarOrigin").layout else {
        panic!("expected circular");
    };
    let Some(InputReference::Picks(selection)) = &polar.axis.inputs[0].reference else {
        panic!("expected picks");
    };
    let Picks::Named(picks) = &selection.picks else {
        panic!("expected named principal axis pick");
    };
    assert!(matches!(
        &picks.as_slice()[0].target,
        PickTarget::Principal {
            entity: PrincipalEntity::ZAxis,
            container: Some(container),
        } if container.as_str().ends_with("#Body")
    ));

    let PatternLayout::Mirror(mirror_origin) = &pattern_op("MirrorOrigin").layout else {
        panic!("expected mirror");
    };
    let Some(InputReference::Picks(selection)) = &mirror_origin.plane.inputs[0].reference else {
        panic!("expected picks");
    };
    let Picks::Named(picks) = &selection.picks else {
        panic!("expected named principal plane pick");
    };
    assert!(matches!(
        &picks.as_slice()[0].target,
        PickTarget::Principal {
            entity: PrincipalEntity::YzPlane,
            container: Some(container),
        } if container.as_str().ends_with("#Body")
    ));
}

#[test]
fn extrude_revolve_helix_and_face_profile_state_and_resolve_picks() {
    use cadmpeg_ir::design::construction::InputReference;
    use cadmpeg_ir::design::ops::swept::{ExtrudeDirection, HelicalSection};
    use cadmpeg_ir::design::selection::{PickTarget, PrincipalEntity};
    let document = r#"<Document SchemaVersion="4" ProgramVersion="1.1" FileVersion="1">
<Objects Count="7">
 <Object type="PartDesign::Body" name="Body" id="1"/>
 <Object type="Sketcher::SketchObject" name="Sketch" id="2"/>
 <Object type="PartDesign::Pad" name="Pad" id="3"/>
 <Object type="PartDesign::Pocket" name="Pocket" id="4"/>
 <Object type="PartDesign::Revolution" name="FaceRevolve" id="5"/>
 <Object type="PartDesign::AdditiveHelix" name="Helix" id="6"/>
 <Object type="PartDesign::SubShapeBinder" name="Binder" id="7"/>
</Objects>
<ObjectData Count="7">
 <Object name="Body"><Properties Count="3">
  <Property name="Group" type="App::PropertyLinkList"><LinkList count="6"><Link value="Sketch"/><Link value="Pad"/><Link value="Pocket"/><Link value="FaceRevolve"/><Link value="Helix"/><Link value="Binder"/></LinkList></Property>
  <Property name="Tip" type="App::PropertyLink"><Link value="Helix"/></Property>
  <Property name="Shape" type="Part::PropertyPartShape"><Part file="Body.Shape.brp"/></Property>
 </Properties></Object>
 <Object name="Sketch"><Properties Count="1">
  <Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property>
 </Properties></Object>
 <Object name="Pad"><Properties Count="2">
  <Property name="BaseFeature" type="App::PropertyLink"><Link value=""/></Property>
  <Property name="Shape" type="Part::PropertyPartShape"><Part file="Pad.Shape.brp"/></Property>
 </Properties></Object>
 <Object name="Pocket"><Properties Count="6">
  <Property name="BaseFeature" type="App::PropertyLink"><Link value="Pad"/></Property>
  <Property name="Profile" type="App::PropertyLinkSub"><LinkSub value="Sketch" count="1"><Sub value=""/></LinkSub></Property>
  <Property name="ReferenceAxis" type="App::PropertyLinkSub"><LinkSub value="Pad" count="1"><Sub value="Edge1"/></LinkSub></Property>
  <Property name="Direction" type="App::PropertyVector"><PropertyVector valueX="0" valueY="0" valueZ="1"/></Property>
  <Property name="Length" type="App::PropertyLength"><Float value="5"/></Property>
  <Property name="Shape" type="Part::PropertyPartShape"><Part file="Pocket.Shape.brp"/></Property>
 </Properties></Object>
 <Object name="FaceRevolve"><Properties Count="7">
  <Property name="BaseFeature" type="App::PropertyLink"><Link value="Pocket"/></Property>
  <Property name="Profile" type="App::PropertyLinkSub"><LinkSub value="Pocket" count="1"><Sub value="Face1"/></LinkSub></Property>
  <Property name="Base" type="App::PropertyVector"><PropertyVector valueX="0" valueY="0" valueZ="0"/></Property>
  <Property name="Axis" type="App::PropertyVector"><PropertyVector valueX="0" valueY="1" valueZ="0"/></Property>
  <Property name="ReferenceAxis" type="App::PropertyLinkSub"><LinkSub value="Sketch" count="1"><Sub value="V_Axis"/></LinkSub></Property>
  <Property name="Angle" type="App::PropertyAngle"><Float value="90"/></Property>
  <Property name="Shape" type="Part::PropertyPartShape"><Part file="FaceRevolve.Shape.brp"/></Property>
 </Properties></Object>
 <Object name="Helix"><Properties Count="11">
  <Property name="BaseFeature" type="App::PropertyLink"><Link value="FaceRevolve"/></Property>
  <Property name="Profile" type="App::PropertyLinkSub"><LinkSub value="Sketch" count="1"><Sub value=""/></LinkSub></Property>
  <Property name="Base" type="App::PropertyVector"><PropertyVector valueX="0" valueY="0" valueZ="0"/></Property>
  <Property name="Axis" type="App::PropertyVector"><PropertyVector valueX="0" valueY="0" valueZ="1"/></Property>
  <Property name="ReferenceAxis" type="App::PropertyLinkSub"><LinkSub value="Sketch" count="1"><Sub value="N_Axis"/></LinkSub></Property>
  <Property name="Pitch" type="App::PropertyLength"><Float value="5"/></Property>
  <Property name="Height" type="App::PropertyLength"><Float value="10"/></Property>
  <Property name="Growth" type="App::PropertyLength"><Float value="0"/></Property>
  <Property name="Turns" type="App::PropertyFloat"><Float value="2"/></Property>
  <Property name="Angle" type="App::PropertyAngle"><Float value="0"/></Property>
  <Property name="Shape" type="Part::PropertyPartShape"><Part file="Helix.Shape.brp"/></Property>
 </Properties></Object>
 <Object name="Binder"><Properties Count="2">
  <Property name="Support" type="App::PropertyXLinkSubList"><XLinkSubList count="1"><XLink name="Pad" sub="Face1"/></XLinkSubList></Property>
  <Property name="Shape" type="Part::PropertyPartShape"><Part file="Binder.Shape.brp"/></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let mut fixture = zip::ZipArchive::new(Cursor::new(include_bytes!(
        "../../../../../corpus/freecad_fcstd/fixtures/design_history.FCStd"
    )))
    .unwrap();
    let mut solid_brep = Vec::new();
    std::io::Read::read_to_end(
        &mut fixture.by_name("Pad.Shape.brp").unwrap(),
        &mut solid_brep,
    )
    .unwrap();
    let result = decode_entries(&[
        ("Document.xml", document.as_bytes()),
        ("Pad.Shape.brp", &solid_brep),
        ("Pocket.Shape.brp", &solid_brep),
        ("FaceRevolve.Shape.brp", &solid_brep),
        ("Helix.Shape.brp", &solid_brep),
        ("Binder.Shape.brp", &solid_brep),
        ("Body.Shape.brp", &solid_brep),
    ])
    .unwrap();
    let ir = result.ir();
    assert_valid_document(ir);

    let pocket = ir
        .design
        .features
        .iter()
        .find(|f| f.id.as_str() == "fcstd:design:feature#Pocket")
        .unwrap();
    let FeatureOperation::Extrude(extrude) = &pocket.definition.operation else {
        panic!("expected extrude");
    };
    let Some(ExtrudeDirection::Along { direction, .. }) = &extrude.direction else {
        panic!("expected along direction");
    };
    let Some(InputReference::Picks(selection)) = &direction.inputs[0].reference else {
        panic!("expected direction picks");
    };
    let Picks::Named(picks) = &selection.picks else {
        panic!("expected named ReferenceAxis pick");
    };
    assert!(matches!(
        picks.as_slice()[0].resolved.as_deref(),
        Some([EntityRef::Edge(_)])
    ));

    let revolve_feature = ir
        .design
        .features
        .iter()
        .find(|f| f.id.as_str() == "fcstd:design:feature#FaceRevolve")
        .unwrap();
    let FeatureOperation::Revolve(revolve) = &revolve_feature.definition.operation else {
        panic!("expected revolve");
    };
    let Picks::Named(profile_picks) = &revolve.profile.picks else {
        panic!("expected named face profile pick");
    };
    assert!(matches!(
        profile_picks.as_slice()[0].resolved.as_deref(),
        Some([EntityRef::Face(_)])
    ));
    let axis = revolve.axis.as_ref().expect("revolve axis");
    let Some(InputReference::Picks(axis_selection)) = &axis.inputs[0].reference else {
        panic!("expected axis picks");
    };
    let Picks::Named(axis_picks) = &axis_selection.picks else {
        panic!("expected named SketchFrame axis pick");
    };
    assert!(matches!(
        &axis_picks.as_slice()[0].target,
        PickTarget::SketchFrame {
            sketch,
            entity: PrincipalEntity::YAxis,
        } if sketch.as_str() == "fcstd:design:sketch#Sketch"
    ));

    let helix_feature = ir
        .design
        .features
        .iter()
        .find(|f| f.id.as_str() == "fcstd:design:feature#Helix")
        .unwrap();
    let FeatureOperation::HelicalSweep(helical) = &helix_feature.definition.operation else {
        panic!("expected helical sweep");
    };
    assert!(matches!(helical.section, HelicalSection::Profile(_)));
    let Some(InputReference::Picks(helix_axis)) = &helical.helix.placement.inputs[0].reference
    else {
        panic!("expected helix axis picks");
    };
    let Picks::Named(helix_picks) = &helix_axis.picks else {
        panic!("expected named helix SketchFrame pick");
    };
    assert!(matches!(
        &helix_picks.as_slice()[0].target,
        PickTarget::SketchFrame {
            sketch,
            entity: PrincipalEntity::ZAxis,
        } if sketch.as_str() == "fcstd:design:sketch#Sketch"
    ));

    let binder_feature = ir
        .design
        .features
        .iter()
        .find(|f| f.id.as_str() == "fcstd:design:feature#Binder")
        .unwrap();
    let FeatureOperation::Stored {
        origin: cadmpeg_ir::design::feature::StoredOrigin::Linked(link),
        ..
    } = &binder_feature.definition.operation
    else {
        panic!("expected linked binder");
    };
    let source = link.source.as_ref().expect("binder source");
    let Picks::Named(binder_picks) = &source.picks else {
        panic!("expected named binder face pick");
    };
    assert!(matches!(
        binder_picks.as_slice()[0].resolved.as_deref(),
        Some([EntityRef::Face(_)])
    ));
}

#[test]
fn part_extrusion_revolve_and_mirror_resolve_current_state_reference_picks() {
    use cadmpeg_ir::design::construction::InputReference;
    use cadmpeg_ir::design::ops::shared::PatternLayout;
    use cadmpeg_ir::design::ops::swept::ExtrudeDirection;
    let document = r#"<Document SchemaVersion="4" ProgramVersion="1.1" FileVersion="1">
<Objects Count="5">
 <Object type="Part::Feature" name="Base" id="1"/>
 <Object type="Sketcher::SketchObject" name="Profile" id="2"/>
 <Object type="Part::Extrusion" name="Extrude" id="3"/>
 <Object type="Part::Revolution" name="Revolve" id="4"/>
 <Object type="Part::Mirroring" name="Mirror" id="5"/>
</Objects>
<ObjectData Count="5">
 <Object name="Base"><Properties Count="1">
  <Property name="Shape" type="Part::PropertyPartShape"><Part file="Base.Shape.brp"/></Property>
 </Properties></Object>
 <Object name="Profile"><Properties Count="1">
  <Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property>
 </Properties></Object>
 <Object name="Extrude"><Properties Count="6">
  <Property name="Base" type="App::PropertyLink"><Link value="Profile"/></Property>
  <Property name="Dir" type="App::PropertyVector"><PropertyVector valueX="0" valueY="0" valueZ="1"/></Property>
  <Property name="DirMode" type="App::PropertyEnumeration"><Integer value="1"/></Property>
  <Property name="DirLink" type="App::PropertyLinkSub"><LinkSub value="Base" count="1"><Sub value="Edge1"/></LinkSub></Property>
  <Property name="LengthFwd" type="App::PropertyDistance"><Float value="10"/></Property>
  <Property name="Solid" type="App::PropertyBool"><Bool value="true"/></Property>
 </Properties></Object>
 <Object name="Revolve"><Properties Count="6">
  <Property name="Source" type="App::PropertyLink"><Link value="Profile"/></Property>
  <Property name="Base" type="App::PropertyVector"><PropertyVector valueX="0" valueY="0" valueZ="0"/></Property>
  <Property name="Axis" type="App::PropertyVector"><PropertyVector valueX="0" valueY="1" valueZ="0"/></Property>
  <Property name="AxisLink" type="App::PropertyLinkSub"><LinkSub value="Base" count="1"><Sub value="Edge2"/></LinkSub></Property>
  <Property name="Angle" type="App::PropertyFloatConstraint"><Float value="90"/></Property>
  <Property name="Solid" type="App::PropertyBool"><Bool value="true"/></Property>
 </Properties></Object>
 <Object name="Mirror"><Properties Count="4">
  <Property name="Source" type="App::PropertyLink"><Link value="Base"/></Property>
  <Property name="Base" type="App::PropertyVector"><PropertyVector valueX="0" valueY="0" valueZ="0"/></Property>
  <Property name="Normal" type="App::PropertyVector"><PropertyVector valueX="0" valueY="0" valueZ="1"/></Property>
  <Property name="MirrorPlane" type="App::PropertyLinkSub"><LinkSub value="Base" count="1"><Sub value="Face1"/></LinkSub></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let result = decode_entries(&[
        ("Document.xml", document.as_bytes()),
        ("Base.Shape.brp", MINIMAL_SOLID_BREP),
    ])
    .unwrap();
    let ir = result.ir();
    assert_valid_document(ir);

    let extrude_feature = ir
        .design
        .features
        .iter()
        .find(|f| f.id.as_str() == "fcstd:design:feature#Extrude")
        .unwrap();
    let FeatureOperation::Extrude(extrude) = &extrude_feature.definition.operation else {
        panic!("expected extrude");
    };
    let Some(ExtrudeDirection::Along { direction, .. }) = &extrude.direction else {
        panic!("expected along direction");
    };
    let Some(InputReference::Picks(dir_selection)) = &direction.inputs[0].reference else {
        panic!("expected dir picks");
    };
    let Picks::Named(dir_picks) = &dir_selection.picks else {
        panic!("expected named DirLink pick");
    };
    assert!(matches!(
        dir_picks.as_slice()[0].resolved.as_deref(),
        Some([EntityRef::Edge(_)])
    ));

    let revolve_feature = ir
        .design
        .features
        .iter()
        .find(|f| f.id.as_str() == "fcstd:design:feature#Revolve")
        .unwrap();
    let FeatureOperation::Revolve(revolve) = &revolve_feature.definition.operation else {
        panic!("expected revolve");
    };
    let Some(InputReference::Picks(axis_selection)) =
        &revolve.axis.as_ref().unwrap().inputs[0].reference
    else {
        panic!("expected axis picks");
    };
    let Picks::Named(axis_picks) = &axis_selection.picks else {
        panic!("expected named AxisLink pick");
    };
    assert!(matches!(
        axis_picks.as_slice()[0].resolved.as_deref(),
        Some([EntityRef::Edge(_)])
    ));

    let mirror_feature = ir
        .design
        .features
        .iter()
        .find(|f| f.id.as_str() == "fcstd:design:feature#Mirror")
        .unwrap();
    let FeatureOperation::Pattern(pattern) = &mirror_feature.definition.operation else {
        panic!("expected pattern");
    };
    let PatternLayout::Mirror(mirror) = &pattern.layout else {
        panic!("expected mirror");
    };
    let Some(InputReference::Picks(plane_selection)) = &mirror.plane.inputs[0].reference else {
        panic!("expected plane picks");
    };
    let Picks::Named(plane_picks) = &plane_selection.picks else {
        panic!("expected named MirrorPlane pick");
    };
    assert!(matches!(
        plane_picks.as_slice()[0].resolved.as_deref(),
        Some([EntityRef::Face(_)])
    ));
}
