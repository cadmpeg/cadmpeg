// SPDX-License-Identifier: Apache-2.0
//! A property whose stored value has no reading costs only that value.

use std::fmt::Write as _;

use crate::native::joint::JointRecord;
use crate::native::{
    AttachmentRecord, DrawingRecord, PropertyBody, PropertyRecord, SemanticAnnotationRecord,
};
use crate::test_support::test_archive::{assert_valid_document, decode_document};
use crate::test_support::{charged_properties, native_arena, of_object, validate_native};
use cadmpeg_ir::codec::DecodeResult;

const GIVEN_UP: &str = "decode/record.unreadable";
const UNRESOLVED: &str = "metadata.persistence-payload-unresolved";

const REVOLUTE: &str = r#"<Property name="JointType" type="App::PropertyEnumeration"><Integer value="0" CustomEnum="true"/><CustomEnumList count="1"><Enum value="Revolute"/></CustomEnumList></Property>"#;
const REFERENCES: &str = r#"<Property name="Reference1" type="App::PropertyXLinkSub"><XLink file="" name="Box"/></Property><Property name="Reference2" type="App::PropertyXLinkSub"><XLink file="" name="Box"/></Property>"#;

/// Decodes a box and `objects`, each a type, a name and its properties, and
/// checks that the box is read.
#[track_caller]
fn decode(objects: &[(&str, &str, &str)]) -> DecodeResult {
    let box_properties = r#"<Property name="Length" type="App::PropertyLength"><Float value="2"/></Property><Property name="Width" type="App::PropertyLength"><Float value="3"/></Property><Property name="Height" type="App::PropertyLength"><Float value="4"/></Property>"#;
    let mut declared = String::new();
    let mut data = String::new();
    let stored = [("Part::Box", "Box", box_properties)];
    let stored = stored.iter().chain(objects);
    for (kind, name, properties) in stored {
        let count = properties.matches("<Property name=").count();
        write!(declared, r#"<Object type="{kind}" name="{name}"/>"#).unwrap();
        write!(
            data,
            r#"<Object name="{name}"><Properties Count="{count}">{properties}</Properties></Object>"#
        )
        .unwrap();
    }
    let count = objects.len() + 1;
    let result = decode_document(&format!(
        r#"<Document SchemaVersion="4" FileVersion="1"><Objects Count="{count}">{declared}</Objects><ObjectData Count="{count}">{data}</ObjectData></Document>"#
    ));
    let result = result.unwrap_or_else(|error| panic!("{objects:?}: {error}"));
    let features = &result.ir().design.features;
    assert!(features.iter().any(|feature| of_object(feature, "Box")));
    assert!(validate_native(result.ir()).is_empty());
    assert_valid_document(result.ir());
    result
}

#[track_caller]
fn assert_charged(result: &DecodeResult, code: &str, property: &str) {
    assert_eq!(charged_properties(result, code), [property], "{code}");
}

fn joints(result: &DecodeResult) -> Vec<JointRecord> {
    native_arena(result.ir(), "joints")
}

#[test]
fn a_damaged_joint_property_leaves_the_joint() {
    for (name, property) in [
        ("Angle", r#"type="App::PropertyAngle"><Float value="abc"/>"#),
        ("Angle", r#"type="App::PropertyFloat"><Float value="NaN"/>"#),
        ("Angle", r#"type="App::PropertyLength"><Float value="15"/>"#),
        (
            "Distance",
            r#"type="App::PropertyLength"><Integer value="3"/>"#,
        ),
        ("LengthMax", r#"type="App::PropertyLength"><Float/>"#),
        (
            "EnableAngleMin",
            r#"type="App::PropertyBool"><Bool value="true"/><Bool value="false"/>"#,
        ),
        (
            "Suppressed",
            r#"type="App::PropertyString"><String value="true"/>"#,
        ),
    ] {
        let properties =
            format!(r#"{REVOLUTE}{REFERENCES}<Property name="{name}" {property}</Property>"#);
        let result = decode(&[("App::FeaturePython", "Joint", &properties)]);
        assert_charged(&result, GIVEN_UP, &format!("Joint:{name}"));
        let [joint] = <[JointRecord; 1]>::try_from(joints(&result)).expect("one joint");
        assert_eq!(joint.kind(), "Revolute");
        assert_eq!(joint.parameters().raw(name), None);
        assert_eq!(joint.references().count(), 2);
    }
}

#[test]
fn a_damaged_joint_connector_leaves_the_other_connector() {
    for (property, damaged) in [
        (
            "Reference1",
            r#"type="App::PropertyLinkSub"><LinkSub value="Box" count="0"/>"#,
        ),
        (
            "Reference1",
            r#"type="App::PropertyXLinkSubList"><XLinkSubList count="2"><XLink file="" name="Box"/><XLink file="" name="Box"/></XLinkSubList>"#,
        ),
    ] {
        let properties = format!(
            r#"{REVOLUTE}<Property name="{property}" {damaged}</Property><Property name="Reference2" type="App::PropertyXLinkSub"><XLink file="" name="Box"/></Property>"#
        );
        let result = decode(&[("App::FeaturePython", "Joint", &properties)]);
        assert_charged(&result, GIVEN_UP, &format!("Joint:{property}"));
        let [joint] = <[JointRecord; 1]>::try_from(joints(&result)).expect("one joint");
        assert_eq!(joint.references().count(), 1);
    }
    let placement = r#"<PropertyPlacement Px="1" Py="0" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/>"#;
    let grounded = format!(
        r#"<Property name="ObjectToGround" type="App::PropertyLinkGlobal"><Link value="Box"/></Property><Property name="Placement" type="App::PropertyPlacement">{placement}{placement}</Property>"#
    );
    let result = decode(&[("App::FeaturePython", "Joint", &grounded)]);
    assert_charged(&result, GIVEN_UP, "Joint:Placement");
    let [joint] = <[JointRecord; 1]>::try_from(joints(&result)).expect("one joint");
    assert_eq!(joint.kind(), "grounded");
    assert_eq!(joint.references().count(), 1);
}

#[test]
fn a_joint_without_one_readable_kind_is_the_only_record_given_up() {
    let ground = r#"<Property name="ObjectToGround" type="App::PropertyLinkGlobal"><Link value="Box"/></Property>"#;
    for (name, properties) in [
        ("ObjectToGround", r#"<Property name="ObjectToGround" type="App::PropertyString"><String value="Box"/></Property>"#.to_owned()),
        ("JointType", r#"<Property name="JointType" type="App::PropertyInteger"><Integer value="0"/></Property>"#.to_owned()),
        ("ObjectToGround", format!("{ground}{REVOLUTE}")),
    ] {
        let good = format!("{REVOLUTE}{REFERENCES}");
        let result = decode(&[
            ("App::FeaturePython", "Joint", &properties),
            ("App::FeaturePython", "Good", &good),
        ]);
        assert_charged(&result, GIVEN_UP, &format!("Joint:{name}"));
        let [joint] = <[JointRecord; 1]>::try_from(joints(&result)).expect("the other joint");
        assert!(joint.object().ends_with("#Good"));
    }
}

/// Enumeration values that `FreeCAD` does not write.
const BROKEN_ENUMERATIONS: [&str; 9] = [
    r#"<String value="First"/>"#,
    "<Integer/>",
    r#"<Integer value="0" CustomEnum="true"/><CustomEnumList count="1"><Wrapper><Enum value="First"/></Wrapper></CustomEnumList>"#,
    r#"<Wrapper><Integer value="0"/></Wrapper><CustomEnumList count="1"><Enum value="First"/></CustomEnumList>"#,
    r#"<Integer value="0" CustomEnum="true"/><CustomEnumList count="1"><Enum value="First"/><Enum value="Second"/></CustomEnumList>"#,
    r#"<Integer value="0" CustomEnum="true"/><CustomEnumList count="2"><Enum value="First"/></CustomEnumList>"#,
    r#"<Integer value="0"/><CustomEnumList count="1"><Enum value="First"/></CustomEnumList>"#,
    r#"<Integer value="0" CustomEnum="true"/><Integer value="1"/><CustomEnumList count="1"><Enum value="First"/></CustomEnumList>"#,
    r#"<Integer value="2" CustomEnum="true"/><CustomEnumList count="1"><Enum value="First"/></CustomEnumList>"#,
];

#[test]
fn each_reader_sees_the_same_broken_enumeration_as_unreadable() {
    for value in BROKEN_ENUMERATIONS {
        let enumeration = |name: &str| {
            format!(r#"<Property name="{name}" type="App::PropertyEnumeration">{value}</Property>"#)
        };
        for (kind, name) in [
            ("App::FeaturePython", "JointType"),
            ("TechDraw::DrawViewPart", "ScaleType"),
            ("Sketcher::SketchObject", "MapMode"),
        ] {
            let scale =
                r#"<Property name="Scale" type="App::PropertyFloat"><Float value="2"/></Property>"#;
            let result = decode(&[(kind, "Damaged", &format!("{}{scale}", enumeration(name)))]);
            assert_charged(&result, UNRESOLVED, &format!("Damaged/{name}"));
            assert!(
                charged_properties(&result, GIVEN_UP).is_empty(),
                "{name}: {value}"
            );
            let properties: Vec<PropertyRecord> = native_arena(result.ir(), "properties");
            let stored = properties.iter().find(|property| property.name == name);
            assert!(matches!(
                stored.expect("retained property").body,
                PropertyBody::Unreadable(_)
            ));
            assert!(joints(&result).is_empty());
            for drawing in &result.ir().model.drawings {
                let view = cadmpeg_core::serde_erase::json::to_value(&drawing.definition).unwrap();
                assert!(view.to_string().contains(r#""scale":2"#), "{view}");
                assert!(!view.to_string().contains("scale_from"), "{view}");
            }
        }
    }
}

#[test]
fn a_damaged_drawing_property_leaves_the_drawing() {
    let view = "TechDraw::DrawViewPart";
    let page = "TechDraw::DrawPage";
    for (kind, name, damaged) in [
        (
            view,
            "X",
            r#"type="App::PropertyDistance"><Float value="10"/><Float value="11"/>"#,
        ),
        (
            view,
            "X",
            r#"type="App::PropertyDistance"><Float Value="12.5"/>"#,
        ),
        (
            view,
            "X",
            r#"type="App::PropertyDistance"><Float value="nan"/>"#,
        ),
        (
            view,
            "X",
            r#"type="App::PropertyString"><String value="1"/>"#,
        ),
        (
            view,
            "Scale",
            r#"type="App::PropertyFloatConstraint"><Float value="1.75" Value="2.5"/>"#,
        ),
        (
            view,
            "Scale",
            r#"type="App::PropertyFloatConstraint"><Float value="-1"/>"#,
        ),
        (
            view,
            "Rotation",
            r#"type="App::PropertyAngle"><Float value="15.5" unit="deg"/>"#,
        ),
        (
            view,
            "Source",
            r#"type="App::PropertyString"><String value="Box"/>"#,
        ),
        (
            view,
            "Direction",
            r#"type="App::PropertyVector"><PropertyVector valueX="0" valueY="0" valueZ="0"/>"#,
        ),
        (
            view,
            "Direction",
            r#"type="App::PropertyVector"><PropertyVector valueX="0" valueY="0" valueZ="1"/><PropertyVector valueX="1" valueY="0" valueZ="0"/>"#,
        ),
        (
            view,
            "Perspective",
            r#"type="App::PropertyBool"><Bool value="maybe"/>"#,
        ),
        (
            page,
            "Template",
            r#"type="App::PropertyLinkList"><LinkList count="2"><Link value="Box"/><Link value="Box"/></LinkList>"#,
        ),
        (
            page,
            "Views",
            r#"type="App::PropertyLink"><Link value="Box"/>"#,
        ),
        (
            "App::Annotation",
            "LabelText",
            r#"type="App::PropertyStringList"><StringList count="2"><String value="a"/></StringList>"#,
        ),
        (
            "App::Annotation",
            "Position",
            r#"type="App::PropertyVector"><PropertyVector valueX="0" valueY="0"/>"#,
        ),
    ] {
        let caption = r#"<Property name="Caption" type="App::PropertyString"><String value="kept"/></Property>"#;
        let properties = format!(r#"<Property name="{name}" {damaged}</Property>{caption}"#);
        let result = decode(&[(kind, "Damaged", &properties)]);
        assert_charged(&result, GIVEN_UP, &format!("Damaged:{name}"));
        if kind != "App::Annotation" {
            let drawings: Vec<DrawingRecord> = native_arena(result.ir(), "drawings");
            let [record] = <[DrawingRecord; 1]>::try_from(drawings).expect("one drawing");
            assert!(record.parameters.contains_key("Caption"));
            assert!(!record.parameters.contains_key(name));
            assert_eq!(result.ir().model.drawings.len(), 1);
        }
    }
}

#[test]
fn a_position_with_one_unreadable_coordinate_keeps_the_other_as_an_option() {
    let views = r#"<Property name="Views" type="App::PropertyLinkList"><LinkList count="1"><Link value="View"/></LinkList></Property>"#;
    let position = r#"<Property name="X" type="App::PropertyDistance"><Float value="nan"/></Property><Property name="Y" type="App::PropertyDistance"><Float value="7"/></Property>"#;
    let result = decode(&[
        ("TechDraw::DrawPage", "Page", views),
        ("TechDraw::DrawViewPart", "View", position),
    ]);
    assert_charged(&result, GIVEN_UP, "View:X");
    let drawings = &result.ir().model.drawings;
    let view = drawings
        .iter()
        .find(|drawing| drawing.id.as_str().contains("#View"))
        .expect("view");
    let options = view
        .native_options
        .keys()
        .chain(view.source_settings.keys());
    assert!(options.into_iter().any(|name| name.as_str() == "fcstd:Y"));
}

#[test]
fn a_damaged_attachment_property_leaves_the_placement() {
    let placement = r#"<Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="5" Py="0" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property>"#;
    for (name, damaged) in [
        (
            "MapMode",
            r#"type="App::PropertyString"><String value="FlatFace"/><String value="Deformed"/>"#,
        ),
        (
            "MapMode",
            r#"type="App::PropertyEnumeration"><Integer value="55"/>"#,
        ),
        (
            "AttachmentSupport",
            r#"type="App::PropertyLinkSub"><LinkSub value="Box" count="1"><Sub value="Face1"/></LinkSub>"#,
        ),
    ] {
        let properties = format!(r#"<Property name="{name}" {damaged}</Property>{placement}"#);
        let result = decode(&[("Sketcher::SketchObject", "Sketch", &properties)]);
        assert_charged(&result, GIVEN_UP, &format!("Sketch:{name}"));
        let records: Vec<AttachmentRecord> = native_arena(result.ir(), "attachments");
        let [record] = <[AttachmentRecord; 1]>::try_from(records).expect("one attachment");
        assert_eq!(record.map_mode, None);
        assert!(record.supports.is_empty());
        assert_eq!(record.placement().expect("placement").rows()[0][3], 5.0);
    }
}

#[test]
fn text_beside_the_element_of_a_value_does_not_hide_the_value() {
    let label = r#"<Property name="LabelText" type="App::PropertyStringList">prefix<StringList count="1"><String value="NOTE"/></StringList></Property>"#;
    let result = decode(&[("App::Annotation", "Note", label)]);
    assert!(charged_properties(&result, GIVEN_UP).is_empty());
    let records: Vec<SemanticAnnotationRecord> = native_arena(result.ir(), "annotations");
    let [record] = <[SemanticAnnotationRecord; 1]>::try_from(records).expect("one annotation");
    assert_eq!(record.text, ["NOTE"]);
}
