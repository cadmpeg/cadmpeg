// SPDX-License-Identifier: Apache-2.0

use super::*;

#[test]
fn rejects_ambiguous_single_source_design_operands() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="8">
 <Object type="Part::Box" name="A" id="1"/>
 <Object type="Part::Box" name="B" id="2"/>
 <Object type="Part::Box" name="C" id="3"/>
 <Object type="Part::Scale" name="Scale" id="4"/>
 <Object type="Part::Offset" name="Offset" id="5"/>
 <Object type="Part::Cut" name="Cut" id="6"/>
 <Object type="Part::Compound" name="Compound" id="7"/>
 <Object type="Part::Sweep" name="Sweep" id="8"/>
</Objects>
<ObjectData Count="8">
 <Object name="A"><Properties Count="3"><Property name="Length" type="App::PropertyLength"><Float value="1"/></Property><Property name="Width" type="App::PropertyLength"><Float value="1"/></Property><Property name="Height" type="App::PropertyLength"><Float value="1"/></Property></Properties></Object>
 <Object name="B"><Properties Count="3"><Property name="Length" type="App::PropertyLength"><Float value="2"/></Property><Property name="Width" type="App::PropertyLength"><Float value="2"/></Property><Property name="Height" type="App::PropertyLength"><Float value="2"/></Property></Properties></Object>
 <Object name="C"><Properties Count="3"><Property name="Length" type="App::PropertyLength"><Float value="3"/></Property><Property name="Width" type="App::PropertyLength"><Float value="3"/></Property><Property name="Height" type="App::PropertyLength"><Float value="3"/></Property></Properties></Object>
 <Object name="Scale"><Properties Count="3">
  <Property name="Base" type="App::PropertyLinkList"><LinkList count="2"><Link value="A"/><Link value="B"/></LinkList></Property>
  <Property name="Uniform" type="App::PropertyBool"><Bool value="true"/></Property>
  <Property name="UniformScale" type="App::PropertyFloat"><Float value="2"/></Property>
 </Properties></Object>
 <Object name="Offset"><Properties Count="3">
  <Property name="Source" type="App::PropertyLinkList"><LinkList count="2"><Link value="A"/><Link value="B"/></LinkList></Property>
  <Property name="Value" type="App::PropertyDistance"><Float value="1"/></Property>
  <Property name="Mode" type="App::PropertyEnumeration"><Integer value="0"/></Property>
 </Properties></Object>
 <Object name="Cut"><Properties Count="2">
  <Property name="Base" type="App::PropertyLinkList"><LinkList count="2"><Link value="A"/><Link value="B"/></LinkList></Property>
  <Property name="Tool" type="App::PropertyLink"><Link value="C"/></Property>
 </Properties></Object>
 <Object name="Compound"><Properties Count="1">
  <Property name="Links" type="App::PropertyLinkList"><LinkList count="0"/></Property>
 </Properties></Object>
 <Object name="Sweep"><Properties Count="4">
  <Property name="Sections" type="App::PropertyLinkList"><LinkList count="1"><Link value="A"/></LinkList></Property>
  <Property name="Spine" type="App::PropertyLinkList"><LinkList count="2"><Link value="B"/><Link value="C"/></LinkList></Property>
  <Property name="Solid" type="App::PropertyBool"><Bool value="false"/></Property>
  <Property name="Frenet" type="App::PropertyBool"><Bool value="false"/></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("ambiguous single-source operands");
    for name in ["Scale", "Offset", "Cut", "Compound", "Sweep"] {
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
    assert_eq!(non_placement_losses(result.report()).len(), 5);
    assert!(non_placement_losses(result.report()).iter().all(|loss| {
        loss.code.namespace() == "fcstd"
            && loss.code.local_code() == "feature.native-kind-retained"
            && loss.severity == cadmpeg_ir::report::Severity::Blocking
    }));
}

#[test]
fn indexed_subelement_selections_resolve_to_the_linked_shape() {
    use cadmpeg_ir::design::feature::FeatureOperation as Operation;
    use cadmpeg_ir::design::ops::dressup::FilletSet;
    use cadmpeg_ir::design::refs::EntityRef;
    use cadmpeg_ir::design::selection::Picks;
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="4">
 <Object type="Part::Feature" name="Base" id="1"/>
 <Object type="PartDesign::Thickness" name="Thickness" id="2"/>
 <Object type="PartDesign::Fillet" name="Fillet" id="3"/>
 <Object type="PartDesign::Chamfer" name="Chamfer" id="4"/>
</Objects>
<ObjectData Count="4">
 <Object name="Base"><Properties Count="1">
  <Property name="Shape" type="Part::PropertyPartShape"><Part file="Base.Shape.brp"/></Property>
 </Properties></Object>
 <Object name="Thickness"><Properties Count="2">
  <Property name="Base" type="App::PropertyLinkSub"><LinkSub value="Base" count="1"><Sub value="Face1"/></LinkSub></Property>
  <Property name="Value" type="App::PropertyLength"><Float value="1"/></Property>
 </Properties></Object>
 <Object name="Fillet"><Properties Count="2">
  <Property name="Base" type="App::PropertyLinkSub"><LinkSub value="Base" count="1"><Sub value=";#1:2;:G.Edge2"/></LinkSub></Property>
  <Property name="Radius" type="App::PropertyLength"><Float value="1"/></Property>
 </Properties></Object>
 <Object name="Chamfer"><Properties Count="2">
  <Property name="Base" type="App::PropertyLinkSub"><LinkSub value="Base" count="2"><Sub value="Edge1"/><Sub value="Edge3"/></LinkSub></Property>
  <Property name="Size" type="App::PropertyLength"><Float value="1"/></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    // One face bounded by two edges.
    let brep = b"CASCADE Topology V1, (c) Matra-Datavision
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
    let bytes = archive_entries(&[
        ("Document.xml", document.as_bytes()),
        ("Base.Shape.brp", brep),
    ]);
    let result = FcstdCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("subelement selections");
    let geometry = &result.ir().geometry;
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
    let Operation::Shell(shell) = operation("Thickness") else {
        panic!("shell")
    };
    let Picks::Named(faces) = &shell.removed.picks else {
        panic!("faces")
    };
    assert!(
        matches!(faces.as_slice(), [pick] if matches!(pick.resolved.as_deref(), Some([EntityRef::Face(id)]) if geometry.faces.iter().any(|face| &face.id == id)))
    );
    assert!(shell
        .removed
        .native
        .as_ref()
        .unwrap()
        .iter()
        .any(|id| id == "fcstd:native:property#Thickness:Base"));
    let Operation::Fillet(fillet) = operation("Fillet") else {
        panic!("fillet")
    };
    let [FilletSet::Edges { edges, .. }] = fillet.sets.as_slice() else {
        panic!("fillet set")
    };
    let Picks::Named(picks) = &edges.picks else {
        panic!("edges")
    };
    assert!(
        matches!(picks.as_slice(), [pick] if matches!(pick.resolved.as_deref(), Some([EntityRef::Edge(id)]) if geometry.edges.iter().any(|edge| &edge.id == id)))
    );
    let Operation::Chamfer(chamfer) = operation("Chamfer") else {
        panic!("chamfer")
    };
    let [set] = chamfer.sets.as_slice() else {
        panic!("chamfer set")
    };
    let Picks::Named(picks) = &set.edges.picks else {
        panic!("chamfer picks")
    };
    assert_eq!(picks.as_slice().len(), 2);
    assert!(picks.as_slice().iter().all(|pick| pick.resolved.is_none()));
    assert!(set
        .edges
        .native
        .as_ref()
        .unwrap()
        .iter()
        .any(|id| id == "fcstd:native:property#Chamfer:Base"));
    assert_valid_document(result.ir());
}
