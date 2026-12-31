// SPDX-License-Identifier: Apache-2.0
//! The principal frames that datum attachments, shapes and whole bodies resolve to.

use cadmpeg_ir::design::construction::{Relation, Subject};
use cadmpeg_ir::design::ops::sketch::SketchPlane;
use cadmpeg_ir::design::selection::{PickTarget, Picks, PrincipalEntity};
use cadmpeg_ir::Codec;

use super::decode;

#[test]
fn object_plane_datum_attachments_on_identity_origin_and_body_features_resolve_principal_frames() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="9">
 <Object type="App::Origin" name="Origin"/>
 <Object type="App::Line" name="X_Axis"/>
 <Object type="PartDesign::Body" name="Body"/>
 <Object type="PartDesign::AdditiveBox" name="Box"/>
 <Object type="PartDesign::AdditiveBox" name="RotatedBox"/>
 <Object type="PartDesign::CoordinateSystem" name="LCS_Origin"/>
 <Object type="PartDesign::CoordinateSystem" name="LCS_Zero"/>
 <Object type="PartDesign::CoordinateSystem" name="LCS_OffsetYZ"/>
 <Object type="PartDesign::CoordinateSystem" name="LCS_Rotated"/>
</Objects>
<ObjectData Count="9">
 <Object name="Origin"><Properties Count="1">
  <Property name="OriginFeatures" type="App::PropertyLinkList"><LinkList count="1"><Link value="X_Axis"/></LinkList></Property>
 </Properties></Object>
 <Object name="X_Axis"><Properties Count="2">
  <Property name="Role" type="App::PropertyString"><String value="X_Axis"/></Property>
  <Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property>
 </Properties></Object>
 <Object name="Body"><Properties Count="3">
  <Property name="Origin" type="App::PropertyLink"><Link value="Origin"/></Property>
  <Property name="Group" type="App::PropertyLinkList"><LinkList count="6"><Link value="Box"/><Link value="RotatedBox"/><Link value="LCS_Origin"/><Link value="LCS_Zero"/><Link value="LCS_OffsetYZ"/><Link value="LCS_Rotated"/></LinkList></Property>
  <Property name="Tip" type="App::PropertyLink"><Link value="RotatedBox"/></Property>
 </Properties></Object>
 <Object name="Box"><Properties Count="4">
  <Property name="Length" type="App::PropertyLength"><Float value="10"/></Property>
  <Property name="Width" type="App::PropertyLength"><Float value="10"/></Property>
  <Property name="Height" type="App::PropertyLength"><Float value="10"/></Property>
  <Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property>
 </Properties></Object>
 <Object name="RotatedBox"><Properties Count="4">
  <Property name="Length" type="App::PropertyLength"><Float value="10"/></Property>
  <Property name="Width" type="App::PropertyLength"><Float value="10"/></Property>
  <Property name="Height" type="App::PropertyLength"><Float value="10"/></Property>
  <Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="0" Q0="0.5" Q1="0.5" Q2="0.5" Q3="0.5"/></Property>
 </Properties></Object>
 <Object name="LCS_Origin"><Properties Count="4">
  <Property name="Support" type="App::PropertyLinkSubList"><LinkSubList count="1"><Link obj="X_Axis" sub=""/></LinkSubList></Property>
  <Property name="MapMode" type="App::PropertyEnumeration"><Integer value="2"/></Property>
  <Property name="AttachmentOffset" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property>
  <Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property>
 </Properties></Object>
 <Object name="LCS_Zero"><Properties Count="4">
  <Property name="Support" type="App::PropertyLinkSubList"><LinkSubList count="1"><Link obj="Box" sub=""/></LinkSubList></Property>
  <Property name="MapMode" type="App::PropertyEnumeration"><Integer value="2"/></Property>
  <Property name="AttachmentOffset" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property>
  <Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property>
 </Properties></Object>
 <Object name="LCS_OffsetYZ"><Properties Count="4">
  <Property name="Support" type="App::PropertyLinkSubList"><LinkSubList count="1"><Link obj="Box" sub=""/></LinkSubList></Property>
  <Property name="MapMode" type="App::PropertyEnumeration"><Integer value="4"/></Property>
  <Property name="AttachmentOffset" type="App::PropertyPlacement"><PropertyPlacement Px="12" Py="0" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property>
  <Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="12" Pz="0" Q0="0.5" Q1="0.5" Q2="0.5" Q3="0.5"/></Property>
 </Properties></Object>
 <Object name="LCS_Rotated"><Properties Count="4">
  <Property name="Support" type="App::PropertyLinkSubList"><LinkSubList count="1"><Link obj="RotatedBox" sub=""/></LinkSubList></Property>
  <Property name="MapMode" type="App::PropertyEnumeration"><Integer value="2"/></Property>
  <Property name="AttachmentOffset" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property>
  <Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="0" Q0="0.5" Q1="0.5" Q2="0.5" Q3="0.5"/></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let decoded = crate::FcstdCodec
        .decode(
            &mut std::io::Cursor::new(crate::test_support::test_archive::archive(document)),
            &cadmpeg_ir::DecodeOptions::default(),
        )
        .unwrap();
    let ir = decoded.ir();
    crate::test_support::test_archive::assert_valid_document(ir);
    let datum_role = |name: &str| {
        let f = ir
            .design
            .features
            .iter()
            .find(|f| f.id.as_str() == format!("fcstd:design:feature#{name}"))
            .unwrap();
        let cadmpeg_ir::design::feature::FeatureOperation::Datum(d) = &f.definition.operation
        else {
            panic!("{name}")
        };
        let cadmpeg_ir::design::ops::datum::DatumElement::Frame(frame) = &d.element else {
            panic!("{name}")
        };
        let input = &frame.inputs[0];
        let target = match &input.reference {
            Some(cadmpeg_ir::design::construction::InputReference::Picks(sel)) => {
                match &sel.picks {
                    Picks::Named(picks) => Some(picks.as_slice()[0].target.clone()),
                    _ => None,
                }
            }
            _ => None,
        };
        (input.role.clone(), target)
    };
    assert!(matches!(
        datum_role("LCS_Origin"),
        (
            Some(cadmpeg_ir::design::construction::InputRole {
                subject: Subject::Whole,
                relation: Relation::Coincident
            }),
            Some(PickTarget::Principal {
                entity: PrincipalEntity::Frame,
                ..
            })
        )
    ));
    // Duplicate zero-offset restatement in the same container falls back to no-role.
    assert_eq!(datum_role("LCS_Zero").0, None);
    assert!(matches!(
        datum_role("LCS_OffsetYZ"),
        (
            Some(cadmpeg_ir::design::construction::InputRole {
                subject: Subject::Whole,
                relation: Relation::Coincident
            }),
            Some(PickTarget::Principal {
                entity: PrincipalEntity::YzPlane,
                ..
            })
        )
    ));
    // Non-identity placement stays honestly unstated.
    assert_eq!(datum_role("LCS_Rotated").0, None);
}

#[test]
fn arch_feature_python_with_shape_projects_as_design_feature_for_sketch_external_geometry() {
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
<Objects Count="2">
 <Object type="Part::FeaturePython" name="Window"/>
 <Object type="Sketcher::SketchObject" name="Sketch"/>
</Objects>
<ObjectData Count="2">
 <Object name="Window"><Properties Count="2">
  <Property name="Proxy" type="App::PropertyPythonObject"><Python value="IldpbmRvdyI=" encoded="yes" module="ArchWindow" class="_Window"/></Property>
  <Property name="Shape" type="Part::PropertyPartShape"><Part file="Window.brp"/></Property>
 </Properties></Object>
 <Object name="Sketch"><Properties Count="3">
  <Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="0"/></Property>
  <Property name="ExternalGeometry" type="App::PropertyLinkSubList"><LinkSubList count="1"><Link obj="Window" sub="Edge1"/></LinkSubList></Property>
  <Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let decoded = crate::test_support::test_archive::decode_entries(&[
        ("Document.xml", document.as_bytes()),
        ("Window.brp", edge_brep.as_bytes()),
    ])
    .unwrap();
    crate::test_support::test_archive::assert_valid_document(decoded.ir());
    assert!(
        decoded
            .report()
            .losses
            .iter()
            .all(|loss| loss.code.local_code() != "design.sketch-source-unread"),
        "{:?}",
        decoded.report().losses
    );
}

#[test]
fn object_xy_on_profile_feature_with_matching_placement_resolves_profile_sketch_frame() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="6">
 <Object type="PartDesign::Body" name="Body"/>
 <Object type="Sketcher::SketchObject" name="Profile"/>
 <Object type="PartDesign::Pad" name="AlignedPad"/>
 <Object type="PartDesign::Pad" name="ShiftedPad"/>
 <Object type="PartDesign::CoordinateSystem" name="LCS_Aligned"/>
 <Object type="PartDesign::CoordinateSystem" name="LCS_Shifted"/>
</Objects>
<ObjectData Count="6">
 <Object name="Body"><Properties Count="2">
  <Property name="Group" type="App::PropertyLinkList"><LinkList count="5"><Link value="Profile"/><Link value="AlignedPad"/><Link value="ShiftedPad"/><Link value="LCS_Aligned"/><Link value="LCS_Shifted"/></LinkList></Property>
  <Property name="Tip" type="App::PropertyLink"><Link value="ShiftedPad"/></Property>
 </Properties></Object>
 <Object name="Profile"><Properties Count="1">
  <Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="0" Q0="0.4999999999999999" Q1="0.4999999999999999" Q2="0.4999999999999999" Q3="0.5000000000000001"/></Property>
 </Properties></Object>
 <Object name="AlignedPad"><Properties Count="3">
  <Property name="Profile" type="App::PropertyLinkSub"><LinkSub value="Profile" count="0"/></Property>
  <Property name="Length" type="App::PropertyLength"><Float value="10"/></Property>
  <Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="0" Q0="0.5" Q1="0.5" Q2="0.5" Q3="0.5"/></Property>
 </Properties></Object>
 <Object name="ShiftedPad"><Properties Count="3">
  <Property name="Profile" type="App::PropertyLinkSub"><LinkSub value="Profile" count="0"/></Property>
  <Property name="Length" type="App::PropertyLength"><Float value="10"/></Property>
  <Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="10" Py="0" Pz="0" Q0="0.5" Q1="0.5" Q2="0.5" Q3="0.5"/></Property>
 </Properties></Object>
 <Object name="LCS_Aligned"><Properties Count="4">
  <Property name="Support" type="App::PropertyLinkSubList"><LinkSubList count="1"><Link obj="AlignedPad" sub=""/></LinkSubList></Property>
  <Property name="MapMode" type="App::PropertyEnumeration"><Integer value="2"/></Property>
  <Property name="AttachmentOffset" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property>
  <Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="0" Q0="0.5" Q1="0.5" Q2="0.5" Q3="0.5"/></Property>
 </Properties></Object>
 <Object name="LCS_Shifted"><Properties Count="4">
  <Property name="Support" type="App::PropertyLinkSubList"><LinkSubList count="1"><Link obj="ShiftedPad" sub=""/></LinkSubList></Property>
  <Property name="MapMode" type="App::PropertyEnumeration"><Integer value="2"/></Property>
  <Property name="AttachmentOffset" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property>
  <Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="10" Py="0" Pz="0" Q0="0.5" Q1="0.5" Q2="0.5" Q3="0.5"/></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let decoded = crate::FcstdCodec
        .decode(
            &mut std::io::Cursor::new(crate::test_support::test_archive::archive(document)),
            &cadmpeg_ir::DecodeOptions::default(),
        )
        .unwrap();
    let ir = decoded.ir();
    crate::test_support::test_archive::assert_valid_document(ir);
    let datum_input = |name: &str| {
        let f = ir
            .design
            .features
            .iter()
            .find(|f| f.id.as_str() == format!("fcstd:design:feature#{name}"))
            .unwrap();
        let cadmpeg_ir::design::feature::FeatureOperation::Datum(d) = &f.definition.operation
        else {
            panic!("{name}")
        };
        let cadmpeg_ir::design::ops::datum::DatumElement::Frame(frame) = &d.element else {
            panic!("{name}")
        };
        let input = &frame.inputs[0];
        let target = match &input.reference {
            Some(cadmpeg_ir::design::construction::InputReference::Picks(sel)) => {
                match &sel.picks {
                    Picks::Named(picks) => Some(picks.as_slice()[0].target.clone()),
                    _ => None,
                }
            }
            _ => None,
        };
        (input.role.clone(), target)
    };
    assert!(matches!(
        datum_input("LCS_Aligned"),
        (
            Some(cadmpeg_ir::design::construction::InputRole {
                subject: Subject::Whole,
                relation: Relation::Coincident
            }),
            Some(PickTarget::SketchFrame {
                sketch,
                entity: PrincipalEntity::Frame
            })
        ) if sketch.as_str() == "fcstd:design:sketch#Profile"
    ));
    assert_eq!(datum_input("LCS_Shifted").0, None);
    let op_losses: Vec<&str> = decoded
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code.local_code() == "feature.operand-not-transferred")
        .map(|loss| loss.message.as_str())
        .collect();
    assert_eq!(op_losses.len(), 1, "{op_losses:?}");
    assert!(op_losses[0].contains("#LCS_Shifted"), "{op_losses:?}");
}

#[test]
fn inertial_cs_states_origin_centroid_only_when_frame_matches_edge_inertia() {
    // Two orthogonal unit-weight line segments forming a symmetric T in XY:
    //   (-10, 0, 0) -> (10, 0, 0)  (length 20, midpoint (0, 0, 0))
    //   (0, 0, 0)   -> (0, 10, 0)  (length 10, midpoint (0, 5, 0))
    // Total length = 30, centroid = (0, 50/30, 0) = (0, 5/3, 0).
    // Principal axes are X, Y, Z.
    let t_brep = "CASCADE Topology V1, (c) Matra-Datavision
Locations 0
Curve2ds 0
Curves 2
1 -10 0 0 1 0 0
1 0 0 0 0 1 0
Polygon3D 0
PolygonOnTriangulations 0
Surfaces 0
Triangulations 0
TShapes 7
Ve 0.001 -10 0 0 0 0 1001000 *
Ve 0.001 10 0 0 0 0 1001000 *
Ve 0.001 0 0 0 0 0 1001000 *
Ve 0.001 0 10 0 0 0 1001000 *
Ed 0.001 1 1 0 1 1 0 0 20 0 1001000 +7 0 -6 0 *
Ed 0.001 1 1 0 1 2 0 0 10 0 1001000 +5 0 -4 0 *
Co 1001000 +3 0 +2 0 *
+1 0 *";
    let cy = 5.0_f64 / 3.0;
    let document = format!(
        r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="4">
 <Object type="Sketcher::SketchObject" name="Support" id="1"/>
 <Object type="Sketcher::SketchObject" name="Aligned" id="2"/>
 <Object type="Sketcher::SketchObject" name="Shifted" id="3"/>
 <Object type="Sketcher::SketchObject" name="Tilted" id="4"/>
</Objects>
<ObjectData Count="4">
 <Object name="Support"><Properties Count="3">
  <Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property>
  <Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="0"/></Property>
  <Property name="Shape" type="Part::PropertyPartShape"><Part file="Support.brp"/></Property>
 </Properties></Object>
 <Object name="Aligned"><Properties Count="4">
  <Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="{cy:.16}" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property>
  <Property name="AttachmentSupport" type="App::PropertyLinkSubList"><LinkSubList count="1"><Link obj="Support" sub=""/></LinkSubList></Property>
  <Property name="MapMode" type="App::PropertyEnumeration"><Integer value="45"/></Property>
  <Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="0"/></Property>
 </Properties></Object>
 <Object name="Shifted"><Properties Count="4">
  <Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="5" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property>
  <Property name="AttachmentSupport" type="App::PropertyLinkSubList"><LinkSubList count="1"><Link obj="Support" sub=""/></LinkSubList></Property>
  <Property name="MapMode" type="App::PropertyEnumeration"><Integer value="45"/></Property>
  <Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="0"/></Property>
 </Properties></Object>
 <Object name="Tilted"><Properties Count="4">
  <Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="{cy:.16}" Pz="0" Q0="0.3826834323650898" Q1="0" Q2="0" Q3="0.9238795325112867"/></Property>
  <Property name="AttachmentSupport" type="App::PropertyLinkSubList"><LinkSubList count="1"><Link obj="Support" sub=""/></LinkSubList></Property>
  <Property name="MapMode" type="App::PropertyEnumeration"><Integer value="45"/></Property>
  <Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="0"/></Property>
 </Properties></Object>
</ObjectData></Document>"#
    );
    let archive = crate::test_support::test_archive::archive_entries(&[
        ("Document.xml", document.as_bytes()),
        ("Support.brp", t_brep.as_bytes()),
    ]);
    let decoded = cadmpeg_ir::codec::Codec::decode(
        &crate::FcstdCodec,
        &mut std::io::Cursor::new(archive),
        &cadmpeg_ir::codec::DecodeOptions::default(),
    )
    .unwrap();
    crate::test_support::test_archive::assert_valid_document(decoded.ir());
    let sketch_role = |name: &str| {
        let sketch = decoded
            .ir()
            .design
            .sketches
            .iter()
            .find(|s| s.id.as_str() == format!("fcstd:design:sketch#{name}"))
            .unwrap();
        let cadmpeg_ir::design::ops::sketch::SketchPlane::Placed(frame) = &sketch.plane else {
            panic!("{name}")
        };
        assert_eq!(frame.inputs.len(), 1);
        frame.inputs[0].role.clone()
    };
    assert_eq!(
        sketch_role("Aligned"),
        Some(cadmpeg_ir::design::construction::InputRole {
            subject: Subject::Origin,
            relation: Relation::Centroid,
        })
    );
    assert_eq!(sketch_role("Shifted"), None);
    assert_eq!(sketch_role("Tilted"), None);
    let unread: Vec<&str> = decoded
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code.local_code() == "design.sketch-support-unread")
        .map(|loss| loss.message.as_str())
        .collect();
    assert_eq!(unread.len(), 2, "{unread:?}");
    assert!(unread.iter().any(|m| m.contains("#Shifted")), "{unread:?}");
    assert!(unread.iter().any(|m| m.contains("#Tilted")), "{unread:?}");
}

#[test]
fn sketch_link_to_whole_body_picks_container_result() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="3">
 <Object type="PartDesign::Body" name="Body" id="1"/>
 <Object type="Part::Box" name="Box" id="2"/>
 <Object type="Sketcher::SketchObject" name="Sketch" id="3"/>
</Objects>
<ObjectData Count="3">
 <Object name="Body"><Properties Count="2">
  <Property name="Group" type="App::PropertyLinkList"><LinkList count="1"><Link value="Box"/></LinkList></Property>
  <Property name="Tip" type="App::PropertyLink"><Link value="Box"/></Property>
 </Properties></Object>
 <Object name="Box"><Properties Count="3">
  <Property name="Length" type="App::PropertyLength"><Float value="10"/></Property>
  <Property name="Width" type="App::PropertyLength"><Float value="10"/></Property>
  <Property name="Height" type="App::PropertyLength"><Float value="10"/></Property>
 </Properties></Object>
 <Object name="Sketch"><Properties Count="3">
  <Property name="AttachmentSupport" type="App::PropertyLinkSubList"><LinkSubList count="1"><Link obj="Body" sub=""/></LinkSubList></Property>
  <Property name="MapMode" type="App::PropertyEnumeration"><Integer value="1"/></Property>
  <Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="0"/></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let ir = decode(document);
    let sketch = ir
        .design
        .sketches
        .iter()
        .find(|s| s.id.as_str() == "fcstd:design:sketch#Sketch")
        .unwrap();
    let SketchPlane::Placed(plane) = &sketch.plane else {
        panic!("expected placed sketch")
    };
    let Picks::Named(members) = &plane.inputs[0]
        .reference
        .as_ref()
        .and_then(|r| match r {
            cadmpeg_ir::design::construction::InputReference::Picks(s) => Some(s),
            cadmpeg_ir::design::construction::InputReference::Built(_) => None,
        })
        .expect("input picks")
        .picks
    else {
        panic!("expected named picks")
    };
    assert!(
        matches!(
            &members.as_slice()[0].target,
            PickTarget::ContainerResult(id) if id.as_str() == "fcstd:design:container#Body"
        ),
        "got {:?}",
        members.as_slice()[0].target
    );
}
