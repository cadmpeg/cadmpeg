// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::serde_erase::json;
use cadmpeg_test_support::decode::demanding;
use std::io::Cursor;

use std::collections::BTreeSet;

use cadmpeg_core::decode::DecodeDepth;
use cadmpeg_ir::design::container::{Container, OrderedKind, Rollback, UnorderedKind};
use cadmpeg_ir::design::evaluation::EvaluationStatus;
use cadmpeg_ir::design::feature::{FeatureOperation, FuzzyTolerance};
use cadmpeg_ir::design::ops::assembly::{Place, PlacementBase};
use cadmpeg_ir::design::ops::body::ScaleFactors;
use cadmpeg_ir::design::parameter::ParameterOwner;
use cadmpeg_ir::design::refs::{Member, Position};
use cadmpeg_ir::{CadIr, Codec, DecodeOptions};

use crate::test_support::test_archive::{
    archive, archive_entries, assert_valid_document, decode_document,
};
use crate::FcstdCodec;

const EPS_COORDINATE: f64 = 1.0e-9;

mod joints;
mod native_values;
mod operations;
mod stated;

const DESIGN_HISTORY: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../corpus/freecad_fcstd/fixtures/design_history.FCStd"
));
const FUZZY_STORED: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../corpus/freecad_fcstd/fixtures/named_constraint_1.1.4_N10a.FCStd"
));
const CORE_OPERATIONS: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../corpus/freecad_fcstd/fixtures/core_operations.FCStd"
));
const BINARY_EXACT_SHAPE: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../corpus/freecad_fcstd/fixtures/binary_exact_shape.FCStd"
));

fn decode(bytes: &[u8], depth: DecodeDepth) -> CadIr {
    let decoded = demanding(&FcstdCodec, bytes, depth).unwrap();
    assert_valid_document(decoded.ir());
    decoded.ir().clone()
}

#[test]
fn body_configuration_table_is_retained_native_and_reported() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="3"><Object type="PartDesign::Body" name="Body" id="1"/><Object type="Part::Feature" name="Base" id="2"/><Object type="Spreadsheet::Sheet" name="Sheet" id="3"/></Objects>
<ObjectData Count="3">
 <Object name="Body"><Properties Count="4">
  <Property name="Group" type="App::PropertyLinkList"><LinkList count="1"><Link value="Base"/></LinkList></Property>
  <Property name="Tip" type="App::PropertyLink"><Link value="Base"/></Property>
  <Property name="Configuration" type="App::PropertyEnumeration" group="Custom" doc="" attr="0" ro="0" hide="0"><Integer value="1" CustomEnum="true"/><CustomEnumList count="2"><Enum value="Small"/><Enum value="Large"/></CustomEnumList></Property>
  <Property name="ExpressionEngine" type="App::PropertyExpressionEngine"><ExpressionEngine count="1"><Expression path=".Configuration.Enum" expression="Sheet.cells[&lt;&lt;A1:A2&gt;&gt;]"/></ExpressionEngine></Property>
 </Properties></Object>
 <Object name="Base"><Properties Count="0"/></Object>
 <Object name="Sheet"><Properties Count="1"><Property name="cells" type="Spreadsheet::PropertySheet"><Cells Count="2"><Cell address="A1" content="Small"/><Cell address="A2" content="Large"/></Cells></Property></Properties></Object>
</ObjectData></Document>"#;
    let loss_code = crate::loss::FreecadLossCode::ParameterConfigurationTableNotTransferred
        .note("")
        .code;
    let malformed = document.replace("CustomEnumList count=\"2\"", "CustomEnumList count=\"3\"");
    let duplicate_binding = document.replace(
        "<ExpressionEngine count=\"1\">",
        "<ExpressionEngine count=\"2\"><Expression path=\".Configuration.Enum\" expression=\"Sheet.cells[&lt;&lt;A1:A2&gt;&gt;]\"/>",
    );
    let unbound = document.replace(".Configuration.Enum", ".Configuration");
    let two_tables = document
        .replace("<Object name=\"Body\"><Properties Count=\"4\">", "<Object name=\"Body\"><Properties Count=\"5\">")
        .replace("  <Property name=\"ExpressionEngine\"", "  <Property name=\"Variant\" type=\"App::PropertyEnumeration\" group=\"Custom\" doc=\"\" attr=\"0\" ro=\"0\" hide=\"0\"><Integer value=\"0\" CustomEnum=\"true\"/><CustomEnumList count=\"1\"><Enum value=\"A\"/></CustomEnumList></Property>\n  <Property name=\"ExpressionEngine\"")
        .replace("<ExpressionEngine count=\"1\">", "<ExpressionEngine count=\"2\"><Expression path=\".Variant.Enum\" expression=\"Sheet.cells[&lt;&lt;A1:A2&gt;&gt;]\"/>");
    for (xml, expected) in [
        (document, 1),
        (malformed.as_str(), 1),
        (duplicate_binding.as_str(), 1),
        (unbound.as_str(), 0),
        (two_tables.as_str(), 2),
    ] {
        let decoded = FcstdCodec
            .decode(&mut Cursor::new(archive(xml)), &DecodeOptions::default())
            .unwrap();
        let ir = decoded.ir();
        assert!(ir
            .model
            .attributes
            .iter()
            .all(|attribute| attribute.name != "Configuration"));
        assert!(ir.design.parameters.iter().all(|parameter| parameter
            .name
            .as_ref()
            .is_none_or(|name| name.as_str() != "Configuration.Enum")));
        let properties = ir
            .native
            .namespace_any("fcstd")
            .unwrap()
            .arena_as::<crate::native::PropertyRecord>("properties")
            .unwrap();
        let enumeration = properties
            .iter()
            .find(|property| property.owner.ends_with("#Body") && property.name == "Configuration")
            .unwrap();
        assert!(enumeration.xml.text().contains("<Enum value=\"Large\"/>"));
        let engine = properties
            .iter()
            .find(|property| {
                property.owner.ends_with("#Body") && property.name == "ExpressionEngine"
            })
            .unwrap();
        assert!(engine.xml.text().contains("Sheet.cells"));
        let losses = decoded
            .report()
            .losses
            .iter()
            .filter(|loss| loss.code == loss_code)
            .collect::<Vec<_>>();
        assert_eq!(losses.len(), expected);
        if expected > 0 {
            assert!(losses
                .iter()
                .any(|loss| loss.message.contains("#Body:Configuration")));
            assert!(losses.iter().all(|loss| loss
                .message
                .contains("configuration table is not stated as configurations")));
        }
        if expected == 2 {
            assert!(losses
                .iter()
                .any(|loss| loss.message.contains("#Body:Variant")));
        }
    }
}

#[test]
fn reports_unstated_feature_outputs_at_decode() {
    let decoded = FcstdCodec
        .decode(
            &mut Cursor::new(CORE_OPERATIONS),
            &DecodeOptions {
                demand: DecodeDepth::Design.into(),
                ..DecodeOptions::default()
            },
        )
        .expect("decode");
    let code = crate::loss::FreecadLossCode::FeatureOutputNotStated
        .note("")
        .code;
    assert!(decoded.report().losses.iter().any(|loss| loss.code == code));
    let empty = archive(
        r#"<Document SchemaVersion="4" FileVersion="1"><Objects Count="0"/><ObjectData Count="0"/></Document>"#,
    );
    let decoded = FcstdCodec
        .decode(&mut Cursor::new(empty), &DecodeOptions::default())
        .expect("empty document");
    assert!(decoded
        .report()
        .losses
        .iter()
        .all(|loss| loss.code.local_code() != "feature.output-not-stated"));
}

#[test]
fn datum_display_shape_with_boundless_plane_emits_no_face_boundary_loss() {
    let boundless_plane = "\
DBRep_DrawableShape

CASCADE Topology V1, (c) Matra-Datavision
Locations 0
Curve2ds 0
Curves 0
Polygon3D 0
PolygonOnTriangulations 0
Surfaces 1
1 0 0 0 0 0 1 1 0 0 0 1 0
Triangulations 0

TShapes 1
Fa
0 1e-07 1 0
2
0101000
*

+1 0
";
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="PartDesign::CoordinateSystem" name="LCS" id="1"/></Objects>
<ObjectData Count="1">
 <Object name="LCS"><Properties Count="2">
  <Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property>
  <Property name="Shape" type="Part::PropertyPartShape"><Part file="PartShape.brp"/></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let decoded = crate::test_support::test_archive::decode_entries(&[
        ("Document.xml", document.as_bytes()),
        ("PartShape.brp", boundless_plane.as_bytes()),
    ])
    .expect("datum decode");
    assert_valid_document(decoded.ir());
    assert!(decoded.ir().geometry.bodies.is_empty());
    assert!(decoded.ir().geometry.faces.is_empty());
    assert!(
        decoded
            .report()
            .losses
            .iter()
            .all(|loss| loss.code.local_code() != "topology.face-boundary-unstated"),
        "{:?}",
        decoded.report().losses
    );
}

#[test]
fn body_names_remain_reachable_through_current_states_after_cadir_write() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="3">
 <Object type="PartDesign::Body" name="Body A" id="1"/>
 <Object type="PartDesign::Feature" name="First" id="2"/>
 <Object type="PartDesign::Body" name="Empty B" id="3"/>
</Objects>
<ObjectData Count="3">
 <Object name="Body A"><Properties Count="2">
  <Property name="Group" type="App::PropertyLinkList"><LinkList count="1"><Link value="First"/></LinkList></Property>
  <Property name="Tip" type="App::PropertyLink"><Link value="First"/></Property>
 </Properties></Object>
 <Object name="First"><Properties Count="0"/></Object>
 <Object name="Empty B"><Properties Count="1">
  <Property name="Tip" type="App::PropertyLink"><Link value=""/></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let ir = decode(&archive(document), DecodeDepth::Design);
    let (written, _) = cadir_round_trip(&ir);
    let objects = written
        .native
        .namespace_any("fcstd")
        .expect("native namespace")
        .arena_as::<crate::native::ObjectRecord>("objects")
        .expect("objects");
    let scope = written.design.scopes.first().expect("design scope");
    let body = written
        .design
        .containers
        .iter()
        .find(|container| container.id().as_str() == "fcstd:design:container#Body%20A")
        .expect("populated body container");
    assert!(scope.roots.contains(body.id()));
    let Container::Ordered { members, .. } = body else {
        panic!("ordered body")
    };
    assert_eq!(members, &[feature("fcstd:design:feature#First")]);
    for (name, expected_at) in [
        (
            "Body A",
            Position::After(feature("fcstd:design:feature#First")),
        ),
        (
            "Empty B",
            Position::Start(
                cadmpeg_ir::design::ids::ContainerId::mint("fcstd:design:container#Empty%20B")
                    .expect("container"),
            ),
        ),
    ] {
        let native_id = crate::native::native_id("object", name);
        let state = scope
            .current
            .iter()
            .find(|state| {
                state
                    .native_ref
                    .as_ref()
                    .is_some_and(|id| id.as_str() == native_id)
            })
            .expect("body current state names its native object");
        assert_eq!(state.at, expected_at);
        let object = objects
            .iter()
            .find(|object| object.id() == &native_id)
            .expect("body native object");
        assert_eq!(object.name(), name);
        assert_eq!(object.type_name, "PartDesign::Body");
    }
}

#[test]
fn constraint_source_is_reachable_from_the_sketch_feature_after_cadir_write() {
    let bytes =
        include_bytes!("../../../../../corpus/freecad_fcstd/fixtures/sketch_constraints.FCStd");
    let ir = decode(bytes, DecodeDepth::Design);
    let (round_trip, _) = cadir_round_trip(&ir);
    let constraint = round_trip
        .design
        .sketch_constraints
        .iter()
        .find(|constraint| constraint.native_ref.is_some())
        .expect("constraint with source property");
    let sketch = round_trip
        .design
        .sketches
        .iter()
        .find(|sketch| sketch.id == constraint.sketch)
        .expect("owning sketch");
    let feature = round_trip
        .design
        .features
        .iter()
        .find(|feature| feature.id == sketch.owner)
        .expect("sketch feature");
    let native = round_trip
        .native
        .namespace_any("fcstd")
        .expect("native namespace");
    let properties = native
        .arena_as::<crate::native::PropertyRecord>("properties")
        .expect("properties");
    let property = properties
        .iter()
        .find(|property| {
            Some(property.id.as_str())
                == constraint
                    .native_ref
                    .as_ref()
                    .map(cadmpeg_ir::ids::Identity::as_str)
        })
        .expect("constraint property");
    let objects = native
        .arena_as::<crate::native::ObjectRecord>("objects")
        .expect("objects");
    let object = objects
        .iter()
        .find(|object| {
            Some(object.id().as_str())
                == feature
                    .native_ref
                    .as_ref()
                    .map(cadmpeg_ir::ids::Identity::as_str)
        })
        .expect("feature object");
    assert_eq!(&property.owner, object.id());
    assert!(property.xml.text().contains("<Constrain"));
    assert!(object
        .data
        .as_ref()
        .expect("object XML")
        .text()
        .contains(property.xml.text()));
}

fn root_bodies(ir: &CadIr) -> BTreeSet<String> {
    ir.model
        .product_definitions
        .iter()
        .find(|definition| definition.is_root())
        .unwrap()
        .bodies
        .iter()
        .map(|body| body.as_str().to_owned())
        .collect()
}

fn document_bodies(ir: &CadIr) -> BTreeSet<String> {
    assert!(ir.model.product_definitions.iter().all(|definition| {
        definition.is_root()
            || matches!(definition.storage, cadmpeg_ir::products::Storage::Embedded)
    }));
    ir.model
        .product_definitions
        .iter()
        .flat_map(|definition| &definition.bodies)
        .map(|body| body.as_str().to_owned())
        .collect()
}

fn feature(id: &str) -> Member {
    Member::Feature(cadmpeg_ir::design::ids::FeatureId::mint(id).unwrap())
}

const GROUP: &str = "fcstd:design:container#document:group";

/// The CADIR write of `ir` read back, and each record id an `arena.omitted`
/// loss of the write names.
pub(super) fn cadir_round_trip(ir: &CadIr) -> (CadIr, BTreeSet<String>) {
    use cadmpeg_ir::codec::write::{CadirEncoder, EncodeInput, Encoder};
    let plan = CadirEncoder.plan(EncodeInput::new(ir, None)).unwrap();
    let omitted = plan
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code.local_code() == "arena.omitted")
        .filter_map(|loss| loss.message.split_once("omitted: "))
        .flat_map(|(_, ids)| ids.split(", ").map(str::to_owned))
        .collect();
    let mut encoded = Vec::new();
    plan.write_to(&mut encoded).unwrap();
    let written = CadIr::from_json(std::str::from_utf8(&encoded).unwrap()).unwrap();
    (written, omitted)
}

/// The members of the scope's root `Group`.
fn group_members(ir: &CadIr) -> BTreeSet<Member> {
    let Some(Container::Unordered {
        kind: UnorderedKind::Group,
        members,
        ..
    }) = ir
        .design
        .containers
        .iter()
        .find(|container| container.id().as_str() == GROUP)
    else {
        panic!("{:?}", ir.design.containers);
    };
    assert!(ir.design.scopes[0]
        .roots
        .iter()
        .any(|root| root.as_str() == GROUP));
    members.clone()
}

#[test]
fn body_container_uses_the_stored_label() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="4"><Object type="PartDesign::Body" name="Body" id="1"/><Object type="PartDesign::Body" name="Unnamed" id="2"/><Object type="Part::Feature" name="First" id="3"/><Object type="Part::Feature" name="Second" id="4"/></Objects>
<ObjectData Count="4">
 <Object name="Body"><Properties Count="2"><Property name="Label" type="App::PropertyString"><String value="A &amp; B"/></Property><Property name="Group" type="App::PropertyLinkList"><LinkList count="1"><Link value="First"/></LinkList></Property></Properties></Object>
 <Object name="Unnamed"><Properties Count="1"><Property name="Group" type="App::PropertyLinkList"><LinkList count="1"><Link value="Second"/></LinkList></Property></Properties></Object>
 <Object name="First"><Properties Count="0"/></Object>
 <Object name="Second"><Properties Count="0"/></Object>
</ObjectData></Document>"#;
    let ir = decode(&archive(document), DecodeDepth::Design);
    for (id, expected) in [
        ("fcstd:design:container#Body", Some("A & B")),
        ("fcstd:design:container#Unnamed", None),
    ] {
        let body = ir
            .design
            .containers
            .iter()
            .find(|container| container.id().as_str() == id)
            .expect("body");
        let Container::Ordered { name, .. } = body else {
            panic!("ordered body")
        };
        assert_eq!(name.as_deref(), expected);
    }
}

#[test]
fn a_partdesign_body_is_an_ordered_body_container_at_its_tip() {
    let decoded = FcstdCodec
        .decode(&mut Cursor::new(DESIGN_HISTORY), &DecodeOptions::default())
        .unwrap();
    let ir = decoded.ir();
    assert_valid_document(ir);
    let design = &ir.design;
    let [scope] = design.scopes.as_slice() else {
        panic!("one scope: {:?}", design.scopes);
    };
    let root = ir
        .model
        .product_definitions
        .iter()
        .find(|definition| definition.is_root())
        .unwrap();
    assert_eq!(scope.definition, root.id);
    let body = design
        .containers
        .iter()
        .find(|container| container.id().as_str() == "fcstd:design:container#Body")
        .unwrap();
    let Container::Ordered {
        kind,
        members,
        rollback,
        ..
    } = body
    else {
        panic!("{body:?}");
    };
    assert_eq!(*kind, OrderedKind::Body);
    assert_eq!(
        members.as_slice(),
        [
            "fcstd:design:feature#PadSketch",
            "fcstd:design:feature#Pad",
            "fcstd:design:feature#PocketSketch",
            "fcstd:design:feature#Pocket",
            "fcstd:design:feature#Fillet",
        ]
        .map(feature)
    );
    assert_eq!(*rollback, Some(Rollback::End));
    assert_eq!(scope.roots.as_slice(), [body.id().clone()]);
    assert_eq!(design.containers.len(), 1);
    let [current] = scope.current.as_slice() else {
        panic!("{:?}", scope.current);
    };
    assert_eq!(
        current.at,
        Position::After(feature("fcstd:design:feature#Fillet"))
    );
    let body_definition = ir
        .model
        .product_definitions
        .iter()
        .find(|definition| definition.source_name.as_deref() == Some("Body"))
        .expect("Body product definition");
    assert_eq!(current.bodies, body_definition.bodies);
    assert!(root.bodies.is_empty());
    assert!(current.bodies[0]
        .as_str()
        .starts_with("fcstd:model:body#Body:Shape:"));
    let sketch = design
        .features
        .iter()
        .find(|feature| feature.id.as_str() == "fcstd:design:feature#PadSketch")
        .unwrap();
    let FeatureOperation::Sketch(sketch) = &sketch.definition.operation else {
        panic!("{:?}", sketch.definition.operation);
    };
    assert_eq!(sketch.as_str(), "fcstd:design:sketch#PadSketch");
    assert!(design.sketches.iter().any(|record| record.id == *sketch));
}

#[test]
fn a_tip_before_the_last_member_rolls_the_body_back() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="3">
 <Object type="PartDesign::Body" name="Body" id="1"/>
 <Object type="Part::Feature" name="First" id="2"/>
 <Object type="Part::Feature" name="Second" id="3"/>
</Objects>
<ObjectData Count="3">
 <Object name="Body"><Properties Count="2">
  <Property name="Group" type="App::PropertyLinkList"><LinkList count="2"><Link value="First"/><Link value="Second"/></LinkList></Property>
  <Property name="Tip" type="App::PropertyLink"><Link value="First"/></Property>
 </Properties></Object>
 <Object name="First"><Properties Count="0"/></Object>
 <Object name="Second"><Properties Count="0"/></Object>
</ObjectData></Document>"#;
    let decoded = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .unwrap();
    let ir = decoded.ir();
    assert_valid_document(ir);
    let Some(Container::Ordered { rollback, .. }) = ir
        .design
        .containers
        .iter()
        .find(|container| container.id().as_str() == "fcstd:design:container#Body")
    else {
        panic!("{:?}", ir.design.containers);
    };
    assert_eq!(
        *rollback,
        Some(Rollback::Before(feature("fcstd:design:feature#Second")))
    );
    assert_eq!(
        ir.design.scopes[0].current[0].at,
        Position::After(feature("fcstd:design:feature#First"))
    );
}

#[test]
fn a_geometry_decode_states_the_root_and_no_design() {
    let decoded = FcstdCodec
        .decode(
            &mut Cursor::new(DESIGN_HISTORY),
            &DecodeOptions {
                demand: cadmpeg_core::decode::DecodeDepth::Geometry.into(),
                ..DecodeOptions::default()
            },
        )
        .unwrap();
    let ir = decoded.ir();
    assert!(ir.design.scopes.is_empty());
    assert!(ir.design.features.is_empty());
    let root = ir
        .model
        .product_definitions
        .iter()
        .find(|definition| definition.is_root())
        .unwrap();
    assert!(root.bodies.is_empty());
    assert_eq!(document_bodies(ir).len(), 1);
    assert!(ir.design.containers.is_empty());
    assert!(ir.design.evaluations.is_empty());
    let design = decode(DESIGN_HISTORY, DecodeDepth::Design);
    assert_eq!(
        ir.model.product_definitions,
        design.model.product_definitions
    );
    assert_eq!(ir.model.occurrences, design.model.occurrences);
}

#[test]
fn an_object_of_a_document_with_no_body_is_a_member_of_the_root_group() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="Part::Feature" name="Stored" id="1"/></Objects>
<ObjectData Count="1"><Object name="Stored"><Properties Count="0"/></Object></ObjectData>
</Document>"#;
    let ir = decode(&archive(document), DecodeDepth::Design);
    let [scope] = ir.design.scopes.as_slice() else {
        panic!("{:?}", ir.design.scopes);
    };
    assert!(ir
        .model
        .product_definitions
        .iter()
        .any(|definition| definition.is_root() && definition.id == scope.definition));
    assert_eq!(
        scope
            .roots
            .iter()
            .map(cadmpeg_ir::design::ids::ContainerId::as_str)
            .collect::<Vec<_>>(),
        [GROUP]
    );
    assert_eq!(
        group_members(&ir),
        BTreeSet::from([feature("fcstd:design:feature#Stored")])
    );
    assert!(matches!(
        ir.design.features[0].definition.operation,
        FeatureOperation::Stored { .. }
    ));
    let (written, omitted) = cadir_round_trip(&ir);
    assert!(
        !omitted.contains("fcstd:design:feature#Stored"),
        "{omitted:?}"
    );
    assert_eq!(written.design.features, ir.design.features);
    assert_eq!(written.design.containers, ir.design.containers);
}

#[test]
fn a_feature_is_named_by_its_stored_label() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="3">
 <Object type="Part::Feature" name="Pad" id="1"/>
 <Object type="Part::Feature" name="Unlabelled" id="2"/>
 <Object type="App::Link" name="Instance" id="3"/>
</Objects>
<ObjectData Count="3">
 <Object name="Pad"><Properties Count="1">
  <Property name="Label" type="App::PropertyString"><String value="Boss &amp; Rim"/></Property>
 </Properties></Object>
 <Object name="Unlabelled"><Properties Count="0"/></Object>
 <Object name="Instance"><Properties Count="2">
  <Property name="Label" type="App::PropertyString"><String value="Spacer"/></Property>
  <Property name="LinkedObject" type="App::PropertyXLink"><XLink file="" name="Unlabelled"/></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let ir = decode(&archive(document), DecodeDepth::Design);
    let name = |id: &str| {
        ir.design
            .features
            .iter()
            .find(|feature| feature.id.as_str() == id)
            .unwrap()
            .name
            .clone()
    };
    assert_eq!(
        name("fcstd:design:feature#Pad").as_deref(),
        Some("Boss & Rim")
    );
    assert_eq!(name("fcstd:design:feature#Unlabelled"), None);
    assert_eq!(
        name("fcstd:design:feature#Instance").as_deref(),
        Some("Spacer")
    );
}

#[test]
fn a_body_with_no_member_states_no_scope_and_no_container() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="PartDesign::Body" name="Body" id="1"/></Objects>
<ObjectData Count="1"><Object name="Body"><Properties Count="1">
  <Property name="Group" type="App::PropertyLinkList"><LinkList count="0"/></Property>
</Properties></Object></ObjectData>
</Document>"#;
    let ir = decode(&archive(document), DecodeDepth::Design);
    assert!(ir.design.scopes.is_empty(), "{:?}", ir.design.scopes);
    assert!(ir.design.containers.is_empty());
}

#[test]
fn a_body_freecad_marks_touched_is_stale() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2">
 <Object type="PartDesign::Body" name="Body" id="1" Touched="1"/>
 <Object type="Part::Feature" name="First" id="2"/>
</Objects>
<ObjectData Count="2">
 <Object name="Body"><Properties Count="2">
  <Property name="Group" type="App::PropertyLinkList"><LinkList count="1"><Link value="First"/></LinkList></Property>
  <Property name="Tip" type="App::PropertyLink"><Link value="First"/></Property>
 </Properties></Object>
 <Object name="First"><Properties Count="0"/></Object>
</ObjectData></Document>"#;
    let stale = decode(&archive(document), DecodeDepth::Design);
    assert_eq!(
        stale.design.scopes[0].current[0].status,
        EvaluationStatus::Stale
    );
    let current = decode(
        &archive(&document.replace(r#" Touched="1""#, "")),
        DecodeDepth::Design,
    );
    assert_eq!(
        current.design.scopes[0].current[0].status,
        EvaluationStatus::Current
    );
}

#[test]
fn a_body_placement_is_its_container_placement() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2">
 <Object type="PartDesign::Body" name="Body" id="1"/>
 <Object type="Part::Feature" name="First" id="2"/>
</Objects>
<ObjectData Count="2">
 <Object name="Body"><Properties Count="3">
  <Property name="Group" type="App::PropertyLinkList"><LinkList count="1"><Link value="First"/></LinkList></Property>
  <Property name="Tip" type="App::PropertyLink"><Link value="First"/></Property>
  <Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="10" Py="0" Pz="5" Q0="0" Q1="0" Q2="ROTATION" Q3="ROTATION"/></Property>
 </Properties></Object>
 <Object name="First"><Properties Count="0"/></Object>
</ObjectData></Document>"#;
    let body_placement = |ir: &CadIr| {
        let Some(Container::Ordered { placement, .. }) = ir
            .design
            .containers
            .iter()
            .find(|container| container.id().as_str() == "fcstd:design:container#Body")
        else {
            panic!("{:?}", ir.design.containers);
        };
        placement.clone()
    };
    // A quarter turn about z: x maps to y, y to -x.
    let turned = decode(
        &archive(&document.replace("ROTATION", &std::f64::consts::FRAC_1_SQRT_2.to_string())),
        DecodeDepth::Design,
    );
    let placement = body_placement(&turned).expect("a stored placement");
    assert!(placement.inputs.is_empty());
    assert!(matches!(
        placement.after.as_slice(),
        [cadmpeg_ir::design::construction::PostStep::Fixed(_)]
    ));
    let frame = placement.resolved.as_ref().expect("a resolved frame");
    let near = |actual: [f64; 3], expected: [f64; 3]| {
        actual
            .iter()
            .zip(expected)
            .all(|(actual, expected)| (actual - expected).abs() < EPS_COORDINATE)
    };
    let origin = frame.origin.get();
    assert!(near([origin.x, origin.y, origin.z], [10.0, 0.0, 5.0]));
    let axis = |axis: cadmpeg_ir::units::UnitVector3| {
        let axis = cadmpeg_ir::math::Vector3::from(axis);
        [axis.x, axis.y, axis.z]
    };
    assert!(near(axis(frame.x_axis), [0.0, 1.0, 0.0]));
    assert!(near(axis(frame.y_axis), [-1.0, 0.0, 0.0]));
    assert!(near(axis(frame.z_axis), [0.0, 0.0, 1.0]));
    let (written, _) = cadir_round_trip(&turned);
    assert_eq!(body_placement(&written), Some(placement));
    let identity = decode(
        &archive(
            &document
                .replace(r#"Q2="ROTATION" Q3="ROTATION""#, r#"Q2="0" Q3="1""#)
                .replace(r#"Px="10" Py="0" Pz="5""#, r#"Px="0" Py="0" Pz="0""#),
        ),
        DecodeDepth::Design,
    );
    // A stored identity with no binding is absent (§2.4).
    assert_eq!(body_placement(&identity), None);
}

#[test]
fn a_part_feature_states_its_placement() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="Part::Compound" name="Compound" id="1"/></Objects>
<ObjectData Count="1"><Object name="Compound"><Properties Count="1">
 <Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="PX" Py="0" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property>
</Properties></Object></ObjectData></Document>"#;
    let placement = |ir: &CadIr| {
        ir.design
            .features
            .iter()
            .find(|feature| feature.id.as_str() == "fcstd:design:feature#Compound")
            .unwrap_or_else(|| panic!("{:?}", ir.design.features))
            .placement
            .clone()
    };
    let moved = decode(&archive(&document.replace("PX", "4")), DecodeDepth::Design);
    let stated = placement(&moved).expect("the feature's Placement");
    assert!(stated.inputs.is_empty());
    let origin = stated
        .resolved
        .as_ref()
        .expect("a resolved frame")
        .origin
        .get();
    assert_eq!([origin.x, origin.y, origin.z], [4.0, 0.0, 0.0]);
    let (written, _) = cadir_round_trip(&moved);
    assert_eq!(written.design.features, moved.design.features);
    // A stored identity with no binding is absent (§2.4).
    let identity = decode(&archive(&document.replace("PX", "0")), DecodeDepth::Design);
    assert_eq!(placement(&identity), None);
}

#[test]
fn a_part_section_states_its_placement() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="3">
 <Object type="Part::Box" name="First" id="1"/>
 <Object type="Part::Box" name="Second" id="2"/>
 <Object type="Part::Section" name="Section" id="3"/>
</Objects>
<ObjectData Count="3">
 <Object name="First"><Properties Count="3"><Property name="Length" type="App::PropertyLength"><Float value="1"/></Property><Property name="Width" type="App::PropertyLength"><Float value="1"/></Property><Property name="Height" type="App::PropertyLength"><Float value="1"/></Property></Properties></Object>
 <Object name="Second"><Properties Count="3"><Property name="Length" type="App::PropertyLength"><Float value="1"/></Property><Property name="Width" type="App::PropertyLength"><Float value="1"/></Property><Property name="Height" type="App::PropertyLength"><Float value="1"/></Property></Properties></Object>
 <Object name="Section"><Properties Count="3">
  <Property name="Base" type="App::PropertyLink"><Link value="First"/></Property>
  <Property name="Tool" type="App::PropertyLink"><Link value="Second"/></Property>
  <Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="3" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let ir = decode(&archive(document), DecodeDepth::Design);
    let section = ir
        .design
        .features
        .iter()
        .find(|feature| feature.id.as_str() == "fcstd:design:feature#Section")
        .unwrap_or_else(|| panic!("{:?}", ir.design.features));
    assert!(matches!(
        section.definition.operation,
        FeatureOperation::Curve(_)
    ));
    // A section applies its `Placement` to its result (§5.10).
    let origin = section
        .placement
        .as_ref()
        .expect("the section's Placement")
        .resolved
        .as_ref()
        .expect("a resolved frame")
        .origin
        .get();
    assert_eq!([origin.x, origin.y, origin.z], [0.0, 3.0, 0.0]);
}

#[test]
fn a_multitransform_stage_is_no_feature() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="4">
 <Object type="PartDesign::Body" name="Body" id="1"/>
 <Object type="Part::Feature" name="Base" id="2"/>
 <Object type="PartDesign::LinearPattern" name="Stage" id="3"/>
 <Object type="PartDesign::MultiTransform" name="Pattern" id="4"/>
</Objects>
<ObjectData Count="4">
 <Object name="Body"><Properties Count="2">
  <Property name="Group" type="App::PropertyLinkList"><LinkList count="3"><Link value="Base"/><Link value="Stage"/><Link value="Pattern"/></LinkList></Property>
  <Property name="Tip" type="App::PropertyLink"><Link value="Pattern"/></Property>
 </Properties></Object>
 <Object name="Base"><Properties Count="0"/></Object>
 <Object name="Stage"><Properties Count="0"/></Object>
 <Object name="Pattern"><Properties Count="1">
  <Property name="Transformations" type="App::PropertyLinkList"><LinkList count="1"><Link value="Stage"/></LinkList></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let ir = decode(&archive(document), DecodeDepth::Design);
    let Some(Container::Ordered { members, .. }) = ir.design.containers.first() else {
        panic!("{:?}", ir.design.containers);
    };
    assert_eq!(
        members.as_slice(),
        ["fcstd:design:feature#Base", "fcstd:design:feature#Pattern"].map(feature)
    );
    assert!(ir
        .design
        .features
        .iter()
        .all(|feature| feature.id.as_str() != "fcstd:design:feature#Stage"));
}

#[test]
fn refine_and_fuzzy_tolerance_are_stated_where_stored() {
    let pad = |ir: &CadIr| {
        ir.design
            .features
            .iter()
            .find(|feature| feature.id.as_str() == "fcstd:design:feature#Pad")
            .unwrap()
            .definition
            .clone()
    };
    let refine_only = pad(&decode(DESIGN_HISTORY, DecodeDepth::Design));
    assert!(refine_only.refine.is_some());
    assert_eq!(refine_only.fuzzy_tolerance, None);
    let both = pad(&decode(FUZZY_STORED, DecodeDepth::Design));
    assert!(both.refine.is_some());
    assert!(matches!(
        both.fuzzy_tolerance,
        Some(FuzzyTolerance::KernelDefault | FuzzyTolerance::Automatic)
    ));
}

#[test]
fn a_parameter_with_an_empty_expression_is_stated_with_its_stored_value() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2">
 <Object type="PartDesign::Body" name="Body" id="1"/>
 <Object type="PartDesign::Pad" name="Pad" id="2"/>
</Objects>
<ObjectData Count="2">
 <Object name="Body"><Properties Count="2">
  <Property name="Group" type="App::PropertyLinkList"><LinkList count="1"><Link value="Pad"/></LinkList></Property>
  <Property name="Tip" type="App::PropertyLink"><Link value="Pad"/></Property>
 </Properties></Object>
 <Object name="Pad"><Properties Count="2">
  <Property name="ExpressionEngine" type="App::PropertyExpressionEngine"><ExpressionEngine count="1"><Expression path="Length" expression="EXPRESSION"/></ExpressionEngine></Property>
  <Property name="Length" type="App::PropertyLength"><Float value="20.0000000000000000"/></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    for text in ["", "  "] {
        let decoded = FcstdCodec
            .decode(
                &mut Cursor::new(archive(&document.replace("EXPRESSION", text))),
                &DecodeOptions::default(),
            )
            .unwrap();
        let ir = decoded.ir();
        assert_valid_document(ir);
        let length = ir
            .design
            .parameters
            .iter()
            .find(|parameter| parameter.id.as_str() == "fcstd:design:parameter#Pad:Length")
            .unwrap_or_else(|| panic!("{:?}", ir.design.parameters));
        let wire = json::to_value(&length.definition).unwrap();
        assert_eq!(wire["value"]["kind"], "neutral", "{wire}");
        assert_eq!(wire["value"]["value"]["text"], "20[mm]", "{wire}");
        let empty = crate::loss::FreecadLossCode::ParameterExpressionEmpty.note("");
        assert_eq!(empty.code.to_string(), "fcstd/parameter.expression-empty");
        assert!(
            decoded
                .report()
                .losses
                .iter()
                .any(|loss| loss.code == empty.code
                    && loss.message.contains("fcstd:design:parameter#Pad:Length")),
            "{:?}",
            decoded.report().losses
        );
    }
}

#[test]
fn a_scoped_root_owns_its_current_states_and_unproduced_shapes_at_every_depth() {
    let design = decode(CORE_OPERATIONS, DecodeDepth::Design);
    let [scope] = design.design.scopes.as_slice() else {
        panic!("{:?}", design.design.scopes);
    };
    let current = scope
        .current
        .iter()
        .flat_map(|state| &state.bodies)
        .map(|body| body.as_str().to_owned())
        .collect::<BTreeSet<_>>();
    let unproduced = scope
        .unproduced
        .iter()
        .map(|body| body.as_str().to_owned())
        .collect::<BTreeSet<_>>();
    assert!(!unproduced.is_empty());
    assert!(current.is_disjoint(&unproduced));
    let owned = document_bodies(&design);
    assert_eq!(owned, &current | &unproduced);
    // A Body member's shape is a state of its Body, which an evaluation
    // states, or the `Tip`'s repeat of the current state: no body of the
    // geometry (§5.4).
    assert!(design
        .geometry
        .bodies
        .iter()
        .all(|body| !body.id.as_str().starts_with("fcstd:model:body#Hole:Shape:")));
    let owners = design
        .model
        .product_definitions
        .iter()
        .flat_map(|definition| &definition.bodies)
        .map(|body| body.as_str().to_owned())
        .collect::<Vec<_>>();
    let mut listed = owners.clone();
    listed.sort();
    listed.dedup();
    assert_eq!(listed.len(), owners.len());
    assert!(design
        .geometry
        .bodies
        .iter()
        .all(|body| owners.contains(&body.id.as_str().to_owned())));
    assert_eq!(
        document_bodies(&decode(CORE_OPERATIONS, DecodeDepth::Geometry)),
        owned
    );
}

#[test]
fn a_group_member_shape_is_its_current_state() {
    let ir = decode(BINARY_EXACT_SHAPE, DecodeDepth::Design);
    let [scope] = ir.design.scopes.as_slice() else {
        panic!("{:?}", ir.design.scopes);
    };
    let carrier = feature("fcstd:design:feature#BinaryCarrier");
    assert_eq!(group_members(&ir), BTreeSet::from([carrier.clone()]));
    let [state] = scope.current.as_slice() else {
        panic!("{:?}", scope.current);
    };
    assert_eq!(state.at, Position::After(carrier));
    let bodies = root_bodies(&ir);
    assert!(!bodies.is_empty());
    assert_eq!(
        state
            .bodies
            .iter()
            .map(|body| body.as_str().to_owned())
            .collect::<BTreeSet<_>>(),
        bodies
    );
    assert!(scope.unproduced.is_empty(), "{:?}", scope.unproduced);
    let (written, omitted) = cadir_round_trip(&ir);
    assert!(
        !omitted.contains("fcstd:design:feature#BinaryCarrier"),
        "{omitted:?}"
    );
    assert_eq!(written.design.scopes, ir.design.scopes);
}

#[test]
fn objects_outside_a_body_are_group_members_with_their_parameters() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="4">
 <Object type="PartDesign::Body" name="Body" id="1"/>
 <Object type="Part::Feature" name="First" id="2"/>
 <Object type="Part::Box" name="Box" id="3"/>
 <Object type="Spreadsheet::Sheet" name="Sheet" id="4"/>
</Objects>
<ObjectData Count="4">
 <Object name="Body"><Properties Count="2">
  <Property name="Group" type="App::PropertyLinkList"><LinkList count="1"><Link value="First"/></LinkList></Property>
  <Property name="Tip" type="App::PropertyLink"><Link value="First"/></Property>
 </Properties></Object>
 <Object name="First"><Properties Count="0"/></Object>
 <Object name="Box"><Properties Count="1">
  <Property name="Length" type="App::PropertyLength"><Float value="10.0000000000000000"/></Property>
 </Properties></Object>
 <Object name="Sheet"><Properties Count="1">
  <Property name="cells" type="Spreadsheet::PropertySheet"><Cells Count="0"/></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let ir = decode(&archive(document), DecodeDepth::Design);
    let [scope] = ir.design.scopes.as_slice() else {
        panic!("{:?}", ir.design.scopes);
    };
    assert_eq!(scope.roots.len(), 2, "{:?}", scope.roots);
    assert!(ir.design.containers.iter().any(|container| matches!(
        container,
        Container::Ordered { kind: OrderedKind::Body, members, .. }
            if members.as_slice() == [feature("fcstd:design:feature#First")]
    )));
    assert_eq!(
        group_members(&ir),
        BTreeSet::from(["fcstd:design:feature#Box", "fcstd:design:feature#Sheet"].map(feature))
    );
    let operation = |id: &str| {
        ir.design
            .features
            .iter()
            .find(|feature| feature.id.as_str() == id)
            .unwrap_or_else(|| panic!("{:?}", ir.design.features))
            .definition
            .operation
            .clone()
    };
    assert_eq!(
        operation("fcstd:design:feature#Sheet"),
        FeatureOperation::Spreadsheet(
            cadmpeg_ir::design::ids::SpreadsheetId::mint("fcstd:design:spreadsheet#Sheet").unwrap()
        )
    );
    let length = ir
        .design
        .parameters
        .iter()
        .find(|parameter| parameter.id.as_str() == "fcstd:design:parameter#Box:Length")
        .unwrap_or_else(|| panic!("{:?}", ir.design.parameters));
    assert_eq!(
        length.owner,
        Some(ParameterOwner::Feature(
            cadmpeg_ir::design::ids::FeatureId::mint("fcstd:design:feature#Box").unwrap()
        ))
    );
    let (written, omitted) = cadir_round_trip(&ir);
    for id in [
        "fcstd:design:feature#Box",
        "fcstd:design:feature#Sheet",
        "fcstd:design:parameter#Box:Length",
    ] {
        assert!(!omitted.contains(id), "{id}: {omitted:?}");
    }
    assert_eq!(written.design.features, ir.design.features);
    assert_eq!(written.design.parameters, ir.design.parameters);
}

#[test]
fn a_spreadsheet_is_a_feature_naming_its_sheet_record() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="Spreadsheet::Sheet" name="Sheet" id="1"/></Objects>
<ObjectData Count="1">
 <Object name="Sheet"><Properties Count="2">
  <Property name="cells" type="Spreadsheet::PropertySheet"><Cells Count="3">
   <Cell address="A1" alias="w" content="12mm"/>
   <Cell address="A2" content="=w * 2"/>
   <Cell address="C1" content="'Title" rowSpan="1" colSpan="2"/>
  </Cells></Property>
  <Property name="columnWidths" type="Spreadsheet::PropertyColumnWidths"><ColumnInfo Count="1"><Column name="C" width="140"/></ColumnInfo></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let ir = decode(&archive(document), DecodeDepth::Design);
    let [sheet] = ir.design.spreadsheets.as_slice() else {
        panic!("{:?}", ir.design.spreadsheets);
    };
    assert_eq!(sheet.id.as_str(), "fcstd:design:spreadsheet#Sheet");
    let cells = sheet
        .cells()
        .iter()
        .map(|cell| (cell.address.a1(), cell.parameter.as_str().to_owned()))
        .collect::<Vec<_>>();
    let cell = |address: &str| format!("fcstd:design:parameter#Sheet:cell:{address}");
    assert_eq!(
        cells,
        ["A1", "A2", "C1"].map(|address| (address.to_owned(), cell(address)))
    );
    assert_eq!(sheet.column_widths().len(), 1);
    assert_eq!(sheet.column_widths()[0].pixels, 140);
    assert_eq!(sheet.merged_ranges().len(), 1);
    let feature = ir
        .design
        .features
        .iter()
        .find(|feature| feature.id.as_str() == "fcstd:design:feature#Sheet")
        .unwrap();
    assert_eq!(
        feature.definition.operation,
        FeatureOperation::Spreadsheet(sheet.id.clone())
    );
    let (written, omitted) = cadir_round_trip(&ir);
    for id in [
        "fcstd:design:spreadsheet#Sheet".to_owned(),
        cell("A1"),
        cell("A2"),
        cell("C1"),
    ] {
        assert!(!omitted.contains(&id), "{id}: {omitted:?}");
    }
    assert_eq!(written.design.spreadsheets, ir.design.spreadsheets);
    assert_eq!(written.design.parameters, ir.design.parameters);
}

/// The `Place` feature of link `Instance`, a member of the root `Group`.
fn instance_place(ir: &CadIr) -> Place {
    let instance = feature("fcstd:design:feature#Instance");
    assert!(group_members(ir).contains(&instance));
    let feature = ir
        .design
        .features
        .iter()
        .find(|feature| Member::Feature(feature.id.clone()) == instance)
        .unwrap_or_else(|| panic!("{:?}", ir.design.features));
    assert_eq!(feature.name, None);
    let FeatureOperation::Place(place) = &feature.definition.operation else {
        panic!("{:?}", feature.definition.operation);
    };
    let occurrence = ir
        .model
        .occurrences
        .iter()
        .find(|occurrence| occurrence.id == place.occurrence)
        .unwrap_or_else(|| panic!("{:?}", ir.model.occurrences));
    assert_eq!(
        occurrence.name.as_deref(),
        Some("fcstd:native:object#Instance")
    );
    (**place).clone()
}

#[test]
fn an_app_link_is_a_place_feature_of_the_group() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="3">
 <Object type="App::Part" name="Product" id="1"/>
 <Object type="Part::Feature" name="Prototype" id="2"/>
 <Object type="App::Link" name="Instance" id="3"/>
</Objects>
<ObjectData Count="3">
 <Object name="Product"><Properties Count="1"><Property name="Group" type="App::PropertyLinkList"><LinkList count="1"><Link value="Prototype"/></LinkList></Property></Properties></Object>
 <Object name="Prototype"><Properties Count="1"><Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="1" Q0="0" Q1="0" Q2="0" Q3="1"/></Property></Properties></Object>
 <Object name="Instance"><Properties Count="4">
  <Property name="LinkedObject" type="App::PropertyXLink"><XLink file="" name="Prototype"/></Property>
  <Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="5" Py="6" Pz="7" Q0="0" Q1="0" Q2="0" Q3="1"/></Property>
  <Property name="ScaleVector" type="App::PropertyVector"><PropertyVector valueX="2" valueY="3" valueZ="4"/></Property>
  <Property name="LinkTransform" type="App::PropertyBool"><Bool value="FOLLOWS"/></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let parent = decode(
        &archive(&document.replace("FOLLOWS", "false")),
        DecodeDepth::Design,
    );
    let place = instance_place(&parent);
    assert_eq!(place.base, Some(PlacementBase::Parent));
    let placement = place.placement.as_ref().expect("the link's Placement");
    assert!(placement.inputs.is_empty());
    let origin = placement
        .resolved
        .as_ref()
        .expect("a resolved frame")
        .origin
        .get();
    assert_eq!([origin.x, origin.y, origin.z], [5.0, 6.0, 7.0]);
    let Some(ScaleFactors::PerAxis {
        factors,
        frame: None,
    }) = &place.scale
    else {
        panic!("{:?}", place.scale);
    };
    assert_eq!(
        factors.clone().map(|factor| match factor {
            Some(cadmpeg_ir::design::dimension::Dimension::Literal(value)) => value.get(),
            other => panic!("{other:?}"),
        }),
        [2.0, 3.0, 4.0]
    );
    assert!(place.constraints.is_empty());
    // A Place has no result of its own (§5.3).
    assert!(parent.design.scopes[0]
        .current
        .iter()
        .all(|state| state.at != Position::After(feature("fcstd:design:feature#Instance"))));
    let (written, _) = cadir_round_trip(&parent);
    assert_eq!(written.design.features, parent.design.features);

    // The object `Prototype` has an occurrence of its own in `Product`.
    let follows = decode(
        &archive(&document.replace("FOLLOWS", "true")),
        DecodeDepth::Design,
    );
    let place = instance_place(&follows);
    assert_eq!(place.base, Some(PlacementBase::OwnOccurrence));
    assert!(place.placement.is_some());

    // At the identity with no scale, a placement under the parent is
    // absent (§2.4); one after the object's own occurrence is stated
    // (§6.7).
    let at_identity = document
        .replace(r#"Px="5" Py="6" Pz="7""#, r#"Px="0" Py="0" Pz="0""#)
        .replace(
            r#"<PropertyVector valueX="2" valueY="3" valueZ="4"/>"#,
            r#"<PropertyVector valueX="1" valueY="1" valueZ="1"/>"#,
        );
    let place = instance_place(&decode(
        &archive(&at_identity.replace("FOLLOWS", "false")),
        DecodeDepth::Design,
    ));
    assert_eq!(
        (place.placement, place.base, place.scale),
        (None, None, None)
    );
    let place = instance_place(&decode(
        &archive(&at_identity.replace("FOLLOWS", "true")),
        DecodeDepth::Design,
    ));
    assert_eq!(place.base, Some(PlacementBase::OwnOccurrence));
    assert!(place.placement.is_some());
    assert_eq!(place.scale, None);
    // A stated scale keeps the identity placement under the parent: `scale`
    // is stated only with a `placement` (§6.7).
    let place = instance_place(&decode(
        &archive(
            &document
                .replace(r#"Px="5" Py="6" Pz="7""#, r#"Px="0" Py="0" Pz="0""#)
                .replace("FOLLOWS", "false"),
        ),
        DecodeDepth::Design,
    ));
    assert_eq!(place.base, Some(PlacementBase::Parent));
    let origin = place
        .placement
        .as_ref()
        .expect("the link's identity Placement")
        .resolved
        .as_ref()
        .expect("a resolved frame")
        .origin
        .get();
    assert_eq!([origin.x, origin.y, origin.z], [0.0, 0.0, 0.0]);
    let Some(ScaleFactors::PerAxis {
        factors,
        frame: None,
    }) = &place.scale
    else {
        panic!("{:?}", place.scale);
    };
    assert_eq!(
        factors.clone().map(|factor| match factor {
            Some(cadmpeg_ir::design::dimension::Dimension::Literal(value)) => value.get(),
            other => panic!("{other:?}"),
        }),
        [2.0, 3.0, 4.0]
    );
}

/// Asserts that a loss of `code` names `object`.
#[track_caller]
fn assert_loss_names(
    decoded: &cadmpeg_ir::DecodeResult,
    code: crate::loss::FreecadLossCode,
    object: &str,
) {
    let code = code.note("").code;
    assert!(
        decoded
            .report()
            .losses
            .iter()
            .any(|loss| loss.code == code && loss.message.contains(object)),
        "{:?}",
        decoded.report().losses
    );
}

#[test]
fn a_link_that_follows_an_object_with_no_own_occurrence_is_a_loss() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="App::Link" name="Instance" id="1"/></Objects>
<ObjectData Count="1"><Object name="Instance"><Properties Count="3">
 <Property name="LinkedObject" type="App::PropertyXLink"><XLink file="other.FCStd" name="Prototype"/></Property>
 <Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="5" Py="6" Pz="7" Q0="0" Q1="0" Q2="0" Q3="1"/></Property>
 <Property name="LinkTransform" type="App::PropertyBool"><Bool value="true"/></Property>
</Properties></Object></ObjectData></Document>"#;
    let decoded = decode_document(document).unwrap();
    let ir = decoded.ir();
    assert_valid_document(ir);
    let place = instance_place(ir);
    assert_eq!(
        (place.placement, place.base, place.scale),
        (None, None, None)
    );
    assert_loss_names(
        &decoded,
        crate::loss::FreecadLossCode::FeatureLinkPlacementUnresolved,
        "Instance",
    );
}

#[test]
fn a_joint_with_a_connector_that_names_no_object_is_a_loss() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="4">
 <Object type="Assembly::AssemblyObject" name="Assembly" id="1"/>
 <Object type="Part::Feature" name="BracketShape" id="2"/>
 <Object type="App::Link" name="Bracket" id="3"/>
 <Object type="App::FeaturePython" name="Broken" id="4"/>
</Objects>
<ObjectData Count="4">
 <Object name="Assembly"><Properties Count="1"><Property name="Group" type="App::PropertyLinkList"><LinkList count="2"><Link value="Bracket"/><Link value="Broken"/></LinkList></Property></Properties></Object>
 <Object name="BracketShape"><Properties Count="0"/></Object>
 <Object name="Bracket"><Properties Count="1"><Property name="LinkedObject" type="App::PropertyXLink"><XLink file="" name="BracketShape"/></Property></Properties></Object>
 <Object name="Broken"><Properties Count="3">
  <Property name="JointType" type="App::PropertyEnumeration"><Integer value="0" CustomEnum="true"/><CustomEnumList count="1"><Enum value="Fixed"/></CustomEnumList></Property>
  <Property name="Reference1" type="App::PropertyXLinkSub"><XLink file="" name="Bracket"/></Property>
  <Property name="Reference2" type="App::PropertyXLinkSub"><XLink file="" name=""/></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let decoded = decode_document(document).unwrap();
    let ir = decoded.ir();
    assert_valid_document(ir);
    assert!(
        ir.design
            .features
            .iter()
            .all(|feature| !crate::test_support::of_object(feature, "Broken")),
        "{:?}",
        ir.design.features
    );
    assert_loss_names(
        &decoded,
        crate::loss::FreecadLossCode::FeatureJointUnresolved,
        "Broken",
    );
}

#[test]
fn an_app_link_array_places_its_elements_in_one_feature() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2"><Object type="Part::Feature" name="Prototype"/><Object type="App::Link" name="Instance"/></Objects>
<ObjectData Count="2"><Object name="Prototype"><Properties Count="0"/></Object>
<Object name="Instance"><Properties Count="5">
<Property name="LinkedObject" type="App::PropertyXLink"><XLink file="" name="Prototype"/></Property>
<Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="5" Py="0" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property>
<Property name="ShowElement" type="App::PropertyBool"><Bool value="false"/></Property>
<Property name="ElementCount" type="App::PropertyIntegerConstraint"><Integer value="2"/></Property>
<Property name="PlacementList" type="App::PropertyPlacementList"><PlacementList file="placements"/></Property>
</Properties></Object></ObjectData></Document>"#;
    let mut placements = 2_u32.to_le_bytes().to_vec();
    for x in [1.0_f64, 2.0] {
        placements.extend(
            [x, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0]
                .into_iter()
                .flat_map(f64::to_le_bytes),
        );
    }
    let ir = decode(
        &archive_entries(&[
            ("Document.xml", document.as_bytes()),
            ("placements", &placements),
        ]),
        DecodeDepth::Design,
    );
    let instance = feature("fcstd:design:feature#Instance");
    assert!(group_members(&ir).contains(&instance));
    let feature = ir
        .design
        .features
        .iter()
        .find(|feature| Member::Feature(feature.id.clone()) == instance)
        .unwrap_or_else(|| panic!("{:?}", ir.design.features));
    let FeatureOperation::PlaceSet(set) = &feature.definition.operation else {
        panic!("{:?}", feature.definition.operation);
    };
    let elements = ir
        .model
        .occurrences
        .iter()
        .filter(|occurrence| {
            occurrence
                .native_ref
                .as_ref()
                .map(cadmpeg_ir::ids::Identity::as_str)
                == Some("fcstd:native:object#Instance")
        })
        .map(|occurrence| occurrence.id.clone())
        .collect::<Vec<_>>();
    assert_eq!(elements.len(), 2);
    assert_eq!(set.occurrences, elements);
    let (written, _) = cadir_round_trip(&ir);
    assert_eq!(written.design.features, ir.design.features);

    // An array of one element is a `Place` that states only its occurrence
    // (§6.7).
    let mut placement = 1_u32.to_le_bytes().to_vec();
    placement.extend(
        [1.0_f64, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0]
            .into_iter()
            .flat_map(f64::to_le_bytes),
    );
    let one = decode(
        &archive_entries(&[
            (
                "Document.xml",
                document
                    .replace(r#"<Integer value="2"/>"#, r#"<Integer value="1"/>"#)
                    .as_bytes(),
            ),
            ("placements", &placement),
        ]),
        DecodeDepth::Design,
    );
    let place = instance_place(&one);
    assert_eq!(
        (place.placement, place.base, place.scale),
        (None, None, None)
    );
}

#[test]
fn missing_unreadable_and_empty_tip_have_distinct_rollback() {
    let template = r#"<Document SchemaVersion="4" FileVersion="1"><Objects Count="2"><Object type="PartDesign::Body" name="Body" id="1"/><Object type="Part::Feature" name="First" id="2"/></Objects><ObjectData Count="2"><Object name="Body"><Properties><Property name="Group" type="App::PropertyLinkList"><LinkList count="1"><Link value="First"/></LinkList></Property>TIP</Properties></Object><Object name="First"><Properties Count="0"/></Object></ObjectData></Document>"#;
    for (tip, empty) in [
        ("", false),
        (
            r#"<Property name="Tip" type="App::PropertyLink"><Link/></Property>"#,
            false,
        ),
        (
            r#"<Property name="Tip" type="App::PropertyLink"><Link value=""/></Property>"#,
            true,
        ),
    ] {
        let decoded = FcstdCodec
            .decode(
                &mut Cursor::new(archive(&template.replace("TIP", tip))),
                &DecodeOptions::default(),
            )
            .unwrap();
        let ir = decoded.ir();
        let Container::Ordered { id, rollback, .. } = ir
            .design
            .containers
            .iter()
            .find(|c| c.id().as_str() == "fcstd:design:container#Body")
            .unwrap()
        else {
            panic!("body")
        };
        if empty {
            assert_eq!(
                *rollback,
                Some(Rollback::Before(feature("fcstd:design:feature#First")))
            );
            assert_eq!(
                ir.design.scopes[0].current[0].at,
                Position::Start(id.clone())
            );
        } else {
            assert_eq!(*rollback, None);
            assert_eq!(
                ir.design.scopes[0].current[0].at,
                Position::After(Member::Container(id.clone()))
            );
        }
        if tip.contains("<Link/>") {
            assert!(decoded
                .report()
                .losses
                .iter()
                .any(|loss| loss.code.to_string().contains("persistence")));
        }
    }
}
