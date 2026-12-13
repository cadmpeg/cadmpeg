// SPDX-License-Identifier: Apache-2.0

use std::fmt::Write;
use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions, DecodeResult};

use crate::test_support::test_archive::{archive, assert_valid_document};
use crate::FcstdCodec;

fn link(name: &str, target: &str) -> String {
    format!(
        r#"<Property name="{name}" type="App::PropertyLink"><Link value="{target}"/></Property>"#
    )
}

fn group(name: &str, members: &[&str]) -> String {
    let mut links = String::new();
    for member in members {
        write!(links, r#"<Link value="{member}"/>"#).expect("member XML");
    }
    format!(
        r#"<Property name="{name}" type="App::PropertyLinkList"><LinkList count="{}">{links}</LinkList></Property>"#,
        members.len()
    )
}

#[derive(Clone, Copy)]
enum LinkMode {
    Local,
    Extended,
    Absent,
}

fn decode(
    profile_b: &str,
    membership: &str,
    grouped_sketches: bool,
    reverse: bool,
    links: LinkMode,
) -> DecodeResult {
    let mut members_a = vec!["PadA", "Extra"];
    let mut members_b = vec!["PadB"];
    if grouped_sketches {
        members_a.insert(0, "SketchA");
        members_b.insert(0, "SketchB");
    }
    let mut objects = vec![
        (
            "Assembly::AssemblyObject",
            "Assembly",
            vec![group("Group", &["LinkA", "LinkB"])],
        ),
        ("App::Link", "LinkA", vec![link("LinkedObject", "BodyA")]),
        ("App::Link", "LinkB", vec![link("LinkedObject", "BodyB")]),
        (
            "PartDesign::Body",
            "BodyA",
            vec![group(membership, &members_a), link("Tip", "Extra")],
        ),
        (
            "PartDesign::Body",
            "BodyB",
            vec![group(membership, &members_b), link("Tip", "PadB")],
        ),
        ("Sketcher::SketchObject", "SketchA", vec![r#"<Property name="ExternalGeometry" type="App::PropertyLinkSubList"><LinkSubList count="1"><Link obj="SketchB" sub="Edge1"/></LinkSubList></Property>"#.to_owned()]),
        ("Sketcher::SketchObject", "SketchB", vec![]),
        ("Sketcher::SketchObject", "Outside", vec![]),
        ("Sketcher::SketchObject", "Orphan", vec![]),
        ("PartDesign::Pad", "PadA", vec![link("Profile", "SketchA")]),
        ("PartDesign::Pad", "PadB", vec![link("Profile", profile_b)]),
        (
            "PartDesign::Pad",
            "Extra",
            vec![link("Profile", "Outside")],
        ),
        ("Part::Feature", "Free", vec![]),
    ];
    match links {
        LinkMode::Local => {}
        LinkMode::Extended => {
            for (_, name, properties) in &mut objects {
                let body = match *name {
                    "LinkA" => "BodyA",
                    "LinkB" => "BodyB",
                    _ => continue,
                };
                *properties = vec![format!(
                    r#"<Property name="LinkedObject" type="App::PropertyXLink"><XLink file="" name="{body}"/></Property>"#
                )];
            }
        }
        LinkMode::Absent => {
            objects.retain(|(_, name, _)| !matches!(*name, "Assembly" | "LinkA" | "LinkB"));
        }
    }
    if reverse {
        objects.reverse();
    }
    let mut declarations = String::new();
    let mut data = String::new();
    for (kind, name, properties) in &objects {
        write!(declarations, r#"<Object type="{kind}" name="{name}"/>"#)
            .expect("object declaration XML");
        write!(
            data,
            r#"<Object name="{name}"><Properties Count="{}">{}</Properties></Object>"#,
            properties.len(),
            properties.concat()
        )
        .expect("object data XML");
    }
    let document = format!(
        r#"<Document SchemaVersion="4" FileVersion="1"><Objects Count="{count}">{declarations}</Objects><ObjectData Count="{count}">{data}</ObjectData></Document>"#,
        count = objects.len()
    );
    let decoded = FcstdCodec
        .decode(
            &mut Cursor::new(archive(&document)),
            &DecodeOptions::default(),
        )
        .expect("synthetic Body history");
    assert_valid_document(decoded.ir());
    decoded
}

fn assert_owner(decoded: &DecodeResult, object: &str, body: Option<&str>) {
    let ir = decoded.ir();
    let feature_id = format!("fcstd:design:feature#{object}");
    let feature = ir
        .design
        .features
        .iter()
        .find(|feature| feature.id.as_str() == feature_id)
        .expect("history feature");
    let expected = body.map(|body| {
        &ir.model
            .product_definitions
            .iter()
            .find(|definition| definition.source_name.as_deref() == Some(body))
            .expect("Body product definition")
            .id
    });
    assert_eq!(feature.component.as_ref(), expected, "{object}");
}

#[test]
fn linked_body_members_and_used_sketches_have_components() {
    for membership in ["Group", "Model"] {
        for grouped_sketches in [false, true] {
            for links in [LinkMode::Local, LinkMode::Extended] {
                let decoded = decode("SketchB", membership, grouped_sketches, false, links);
                for (link, body) in [("LinkA", "BodyA"), ("LinkB", "BodyB")] {
                    let ir = decoded.ir();
                    let definition = ir
                        .model
                        .product_definitions
                        .iter()
                        .find(|definition| definition.source_name.as_deref() == Some(body))
                        .expect("Body definition");
                    let occurrence = ir
                        .model
                        .occurrences
                        .iter()
                        .find(|occurrence| {
                            occurrence.native_ref.as_ref().is_some_and(|id| {
                                id.as_str() == format!("fcstd:native:object#{link}")
                            })
                        })
                        .expect("link occurrence");
                    assert_eq!(occurrence.prototype, definition.id);
                }
                for (object, body) in [
                    ("PadA", "BodyA"),
                    ("Extra", "BodyA"),
                    ("SketchA", "BodyA"),
                    ("Outside", "BodyA"),
                    ("PadB", "BodyB"),
                    ("SketchB", "BodyB"),
                ] {
                    assert_owner(&decoded, object, Some(body));
                }
                assert_component_loss(&decoded, "Outside", "inferred", &["BodyA"]);
                if grouped_sketches {
                    assert_owner(&decoded, "SketchB", Some("BodyB"));
                    assert!(!component_losses(&decoded)
                        .iter()
                        .any(|message| message.contains("#SketchB\"")));
                }
                assert_owner(&decoded, "Free", None);
                assert_owner(&decoded, "Orphan", None);
            }
        }
    }
}

#[test]
fn sketches_used_by_two_bodies_have_no_component() {
    for grouped_sketches in [false, true] {
        for reverse in [false, true] {
            let decoded = decode(
                "SketchA",
                "Group",
                grouped_sketches,
                reverse,
                LinkMode::Local,
            );
            assert_owner(&decoded, "SketchA", grouped_sketches.then_some("BodyA"));
            if !grouped_sketches {
                assert_component_loss(&decoded, "SketchA", "withheld", &["BodyA", "BodyB"]);
            }
            assert_owner(&decoded, "PadA", Some("BodyA"));
            assert_owner(&decoded, "PadB", Some("BodyB"));
            assert_owner(&decoded, "Outside", Some("BodyA"));
            assert_owner(&decoded, "SketchB", grouped_sketches.then_some("BodyB"));
        }
    }
}

#[test]
fn bodies_without_links_own_their_history() {
    let decoded = decode("SketchB", "Group", false, false, LinkMode::Absent);
    for (object, body) in [
        ("PadA", "BodyA"),
        ("SketchA", "BodyA"),
        ("Outside", "BodyA"),
        ("PadB", "BodyB"),
        ("SketchB", "BodyB"),
    ] {
        assert_owner(&decoded, object, Some(body));
    }
}

fn component_losses(decoded: &DecodeResult) -> Vec<&str> {
    decoded
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code.local_code() == "design.component-unstated")
        .map(|loss| loss.message.as_str())
        .collect()
}

fn assert_component_loss(decoded: &DecodeResult, sketch: &str, action: &str, bodies: &[&str]) {
    let messages = component_losses(decoded);
    let message = messages
        .iter()
        .find(|message| message.contains(&format!("#{sketch}\"")))
        .expect("component loss");
    assert!(message.contains(action));
    for body in bodies {
        assert!(message.contains(body));
    }
}

#[test]
fn unused_sketch_has_no_component_and_no_component_loss() {
    let decoded = decode("SketchB", "Group", true, false, LinkMode::Local);
    assert_owner(&decoded, "Orphan", None);
    assert!(!component_losses(&decoded)
        .iter()
        .any(|message| message.contains("#Orphan\"")));
}

fn decode_carrier(name: &str, listed: bool, dependency: bool) -> DecodeResult {
    let members = if listed {
        vec!["Member", "Sketch"]
    } else {
        vec!["Member"]
    };
    let property = if dependency {
        r#"<Property name="Profile" type="App::PropertyLink"><Unreadable/></Property>"#.to_owned()
    } else if matches!(name, "ExternalGeometry" | "Support") {
        format!(
            r#"<Property name="{name}" type="App::PropertyLinkSubList"><LinkSubList count="1"><Link obj="Sketch" sub="Edge1"/></LinkSubList></Property>"#
        )
    } else if name == "Sections" {
        group(name, &["Sketch"])
    } else {
        link(name, "Sketch")
    };
    let deps = if dependency {
        r#"<ObjectDeps Name="Body" Count="0"/><ObjectDeps Name="Member" Count="1"><Dep Name="Sketch"/></ObjectDeps><ObjectDeps Name="Sketch" Count="0"/>"#
    } else {
        ""
    };
    let document = format!(
        r#"<Document SchemaVersion="4"><Objects Count="3"{dependency_attribute}>{deps}<Object type="PartDesign::Body" name="Body"/><Object type="PartDesign::Loft" name="Member"/><Object type="Sketcher::SketchObject" name="Sketch"/></Objects><ObjectData Count="3"><Object name="Body"><Properties Count="2">{group}{tip}</Properties></Object><Object name="Member"><Properties Count="1">{property}</Properties></Object><Object name="Sketch"><Properties Count="0"/></Object></ObjectData></Document>"#,
        dependency_attribute = if dependency {
            r#" Dependencies="1""#
        } else {
            ""
        },
        group = group("Group", &members),
        tip = link("Tip", "Member")
    );
    let decoded = FcstdCodec
        .decode(
            &mut Cursor::new(archive(&document)),
            &DecodeOptions::default(),
        )
        .expect("synthetic carrier");
    assert_valid_document(decoded.ir());
    decoded
}

#[test]
fn section_and_path_carriers_assign_sketch_components() {
    for name in ["Sections", "Spine", "Path", "AuxiliarySpine"] {
        let decoded = decode_carrier(name, false, false);
        assert_owner(&decoded, "Sketch", Some("Body"));
        assert_component_loss(&decoded, "Sketch", "inferred", &["Body"]);
        assert!(component_losses(&decoded)
            .iter()
            .any(|message| message.contains(name)));
    }
}

#[test]
fn other_member_links_assign_sketch_components_with_named_fallbacks() {
    for name in ["ExternalGeometry", "Support", "OtherLink"] {
        let decoded = decode_carrier(name, false, false);
        assert_owner(&decoded, "Sketch", Some("Body"));
        assert_component_loss(&decoded, "Sketch", "inferred", &["Body"]);
        assert!(component_losses(&decoded).iter().any(
            |message| message.contains(&format!("fallback fcstd:native:object#Member.{name}"))
        ));
    }
}

#[test]
fn unreadable_operand_uses_object_dependencies_for_component() {
    let decoded = decode_carrier("Profile", false, true);
    assert_owner(&decoded, "Sketch", Some("Body"));
    assert_component_loss(&decoded, "Sketch", "inferred", &["Body"]);
    assert!(component_losses(&decoded)
        .iter()
        .any(|message| message.contains("ObjectDeps")));
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| loss.code.local_code() == "metadata.persistence-payload-unresolved"));
}

#[test]
fn listed_sketch_has_no_component_assumption_for_fallback_links() {
    for name in ["Sections", "ExternalGeometry", "Support"] {
        let decoded = decode_carrier(name, true, false);
        assert_owner(&decoded, "Sketch", Some("Body"));
        assert!(component_losses(&decoded).is_empty());
    }
}
