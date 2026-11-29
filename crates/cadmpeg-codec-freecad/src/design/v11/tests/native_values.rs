// SPDX-License-Identifier: Apache-2.0

use std::io::Cursor;

use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::refs::{Member, Position};
use cadmpeg_ir::design::selection::{Anchor, PickTarget, Picks};
use cadmpeg_ir::{Codec, DecodeOptions};

use crate::test_support::test_archive::{archive, assert_valid_document};

fn document(support: &str, first_group: &str, second_group: &str) -> String {
    format!(
        r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="7"><Object type="PartDesign::Body" name="FirstBody"/><Object type="PartDesign::Body" name="SecondBody"/><Object type="PartDesign::FeatureBase" name="First"/><Object type="Sketcher::SketchObject" name="Sketch"/><Object type="PartDesign::SubShapeBinder" name="Bind"/><Object type="PartDesign::FeatureBase" name="Later"/><Object type="PartDesign::FeatureBase" name="Other"/></Objects>
<ObjectData Count="7">
<Object name="FirstBody"><Properties Count="1"><Property name="Group" type="App::PropertyLinkList"><LinkList count="{}">{first_group}</LinkList></Property></Properties></Object>
<Object name="SecondBody"><Properties Count="1"><Property name="Group" type="App::PropertyLinkList"><LinkList count="1">{second_group}</LinkList></Property></Properties></Object>
<Object name="First"><Properties Count="0"/></Object><Object name="Sketch"><Properties Count="0"/></Object><Object name="Later"><Properties Count="0"/></Object><Object name="Other"><Properties Count="0"/></Object>
<Object name="Bind"><Properties Count="1"><Property name="Support" type="App::PropertyXLinkSubList"><XLinkSubList count="{}">{support}</XLinkSubList></Property></Properties></Object>
</ObjectData></Document>"#,
        first_group.matches("<Link ").count(),
        support.matches("<XLink ").count()
    )
}

#[test]
fn binder_anchors_follow_body_and_group_order() {
    let cases = [
        (
            "later body",
            "Other",
            "<Link value=\"First\"/><Link value=\"Sketch\"/><Link value=\"Bind\"/>",
            "<Link value=\"Other\"/>",
            Some("Other"),
        ),
        (
            "earlier body",
            "First",
            "<Link value=\"Other\"/><Link value=\"Sketch\"/><Link value=\"Bind\"/>",
            "<Link value=\"First\"/>",
            Some("First"),
        ),
        (
            "own sketch",
            "Sketch",
            "<Link value=\"First\"/><Link value=\"Sketch\"/><Link value=\"Bind\"/>",
            "<Link value=\"Other\"/>",
            Some("input"),
        ),
        (
            "later feature",
            "Later",
            "<Link value=\"First\"/><Link value=\"Bind\"/><Link value=\"Later\"/>",
            "<Link value=\"Other\"/>",
            None,
        ),
        (
            "root group result",
            "Later",
            "<Link value=\"First\"/><Link value=\"Sketch\"/>",
            "<Link value=\"Other\"/>",
            Some("Later"),
        ),
        (
            "root binder",
            "First",
            "<Link value=\"First\"/><Link value=\"Sketch\"/><Link value=\"Later\"/>",
            "<Link value=\"Other\"/>",
            Some("current"),
        ),
    ];
    for (case, support, first, second, expected) in cases {
        let xml = document(
            &format!(r#"<XLink name="{support}" sub="Face1"/>"#),
            first,
            second,
        );
        let result = crate::FcstdCodec
            .decode(&mut Cursor::new(archive(&xml)), &DecodeOptions::default())
            .unwrap();
        let ir = result.ir();
        assert_valid_document(ir);
        let feature = ir
            .design
            .features
            .iter()
            .find(|f| f.id.as_str().ends_with("#Bind"))
            .unwrap();
        let FeatureOperation::Native { native_options, .. } = &feature.definition.operation else {
            panic!("{case}")
        };
        match expected {
            None => {
                assert!(!native_options.contains_key("fcstd:Support"), "{case}");
                assert!(
                    result
                        .report()
                        .losses
                        .iter()
                        .any(
                            |loss| loss.code.local_code() == "feature.native-value-omitted"
                                && loss.message.contains(feature.id.as_str())
                        ),
                    "{case}"
                );
            }
            Some(expected) => {
                let NativeOption::OrderedSelection(selection) = &native_options["fcstd:Support"]
                else {
                    panic!("{case}")
                };
                match expected {
                    "input" => assert_eq!(selection.at, Anchor::Input, "{case}"),
                    "current" => assert_eq!(selection.at, Anchor::Current, "{case}"),
                    name => assert!(
                        matches!(&selection.at, Anchor::Pinned(Position::After(Member::Feature(id))) if id.as_str().ends_with(&format!("#{name}"))),
                        "{case}: {:?}",
                        selection.at
                    ),
                }
            }
        }
    }
}

#[test]
fn binder_keeps_unresolved_support_in_order_and_charges_it() {
    let xml = document(
        r#"<XLink name="First" sub="Face1"/><XLink file="external.FCStd" name="Remote" sub="Edge2"/>"#,
        "<Link value=\"First\"/><Link value=\"Sketch\"/><Link value=\"Bind\"/>",
        "<Link value=\"Other\"/>",
    );
    let result = crate::FcstdCodec
        .decode(&mut Cursor::new(archive(&xml)), &DecodeOptions::default())
        .unwrap();
    let ir = result.ir();
    assert_valid_document(ir);
    let feature = ir
        .design
        .features
        .iter()
        .find(|f| f.id.as_str().ends_with("#Bind"))
        .unwrap();
    let FeatureOperation::Native { native_options, .. } = &feature.definition.operation else {
        panic!()
    };
    let NativeOption::OrderedSelection(selection) = &native_options["fcstd:Support"] else {
        panic!()
    };
    let Picks::Named(picks) = &selection.picks else {
        panic!()
    };
    assert!(
        matches!(picks.as_slice(), [first, second] if matches!(first.target, PickTarget::Native { within: Some(_) }) && matches!(second.target, PickTarget::Native { within: None }) && second.native.as_ref().is_some_and(|name| matches!(&name.value, cadmpeg_ir::design::names::NativeNameValue::Text(value) if value.as_str() == "Remote.Edge2")))
    );
    assert!(result
        .report()
        .losses
        .iter()
        .any(
            |loss| loss.code.local_code() == "feature.native-value-omitted"
                && loss.message.contains(feature.id.as_str())
        ));
}
