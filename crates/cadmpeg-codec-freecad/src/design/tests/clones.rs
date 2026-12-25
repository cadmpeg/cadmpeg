// SPDX-License-Identifier: Apache-2.0
//! `Draft` clones outside a CAM job, with the shapes that `cam-1.1.4.FCStd`
//! stores for a boolean and for its clone at (100, 5, 0).

use cadmpeg_ir::design::feature::{FeatureOperation, Link, StoredOrigin};
use cadmpeg_ir::design::selection::{PickTarget, Picks};
use cadmpeg_ir::CadIr;

use crate::test_support::test_archive::{assert_valid_document, decode_entries, entry_payloads};

const CAM: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../corpus/freecad_fcstd/fixtures/cam/cam-1.1.4.FCStd"
));

const NOT_TRANSFERRED: &str = "feature.clone-not-transferred";

/// The stored properties of a clone that a case changes.
struct Stored<'a> {
    x: &'a str,
    scale: &'a str,
    fuse: bool,
    objects: &'a [&'a str],
    more: &'a str,
}

const MOVED: Stored<'static> = Stored {
    x: "100",
    scale: "1",
    fuse: false,
    objects: &["Cut"],
    more: "",
};

/// The model of a clone of `Cut`, and the messages of its clone losses.
fn decode(stored: &Stored<'_>) -> (CadIr, Vec<String>) {
    let Stored {
        x,
        scale,
        fuse,
        objects,
        more,
    } = stored;
    let links = objects
        .iter()
        .map(|object| format!(r#"<Link value="{object}"/>"#))
        .collect::<Vec<_>>()
        .concat();
    let count = objects.len();
    let properties = 6 + usize::from(!more.is_empty());
    let document = format!(
        r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="3"><Object type="Part::Feature" name="Cut" id="1"/><Object type="Part::Feature" name="Other" id="2"/><Object type="Part::FeaturePython" name="Copy" id="3"/></Objects>
<ObjectData Count="3">
<Object name="Cut"><Properties Count="1"><Property name="Shape" type="Part::PropertyPartShape"><Part file="Cut.Shape.brp"/></Property></Properties></Object>
<Object name="Other"><Properties Count="0"/></Object>
<Object name="Copy"><Properties Count="{properties}">
<Property name="Objects" type="App::PropertyLinkListGlobal"><LinkList count="{count}">{links}</LinkList></Property>
<Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="{x}" Py="5" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property>
<Property name="Proxy" type="App::PropertyPythonObject"><Python value="IkNsb25lIg==" encoded="yes" module="draftobjects.clone" class="Clone"/></Property>
<Property name="Scale" type="App::PropertyVector"><PropertyVector valueX="{scale}" valueY="1" valueZ="1"/></Property>
<Property name="Fuse" type="App::PropertyBool"><Bool value="{fuse}"/></Property>
<Property name="Shape" type="Part::PropertyPartShape"><Part file="Clone001.Shape.brp"/></Property>{more}
</Properties></Object>
</ObjectData></Document>"#
    );
    let payloads = entry_payloads(CAM);
    let entry = |name: &str| payloads[name].as_slice();
    let decoded = decode_entries(&[
        ("Document.xml", document.as_bytes()),
        ("Cut.Shape.brp", entry("Cut.Shape.brp")),
        ("Clone001.Shape.brp", entry("Clone001.Shape.brp")),
    ])
    .unwrap();
    assert_valid_document(decoded.ir());
    let messages = decoded
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code.local_code() == NOT_TRANSFERRED)
        .map(|loss| loss.message.clone())
        .collect();
    (decoded.ir().clone(), messages)
}

fn copy(ir: &CadIr) -> Option<&cadmpeg_ir::design::feature::Feature> {
    ir.design
        .features
        .iter()
        .find(|feature| crate::test_support::of_object(feature, "Copy"))
}

fn link(ir: &CadIr) -> Option<&Link> {
    match &copy(ir)?.definition.operation {
        FeatureOperation::Stored {
            origin: StoredOrigin::Linked(link),
            ..
        } => Some(link),
        _ => None,
    }
}

#[test]
fn a_clone_links_its_source_at_its_own_placement() {
    let (ir, messages) = decode(&MOVED);
    assert!(messages.is_empty(), "{messages:?}");
    let link = link(&ir).unwrap();
    let Picks::Named(picks) = &link.source.as_ref().unwrap().picks else {
        panic!("{:?}", link.source);
    };
    assert!(matches!(
        picks.as_slice(),
        [pick] if matches!(&pick.target, PickTarget::FeatureResult(id) if id.as_str().ends_with("#Cut"))
    ));
    let moved = link.transform.unwrap().affine_rows();
    assert_eq!(moved.map(|row| row[3]), [100.0, 5.0, 0.0]);
    assert!(copy(&ir).unwrap().placement.is_none());
}

#[test]
fn a_clone_that_is_not_its_source_moved_stays_native_with_the_cause() {
    let cases = [
        (Stored { x: "90", ..MOVED }, "its stored shape is not"),
        (
            Stored {
                scale: "2",
                ..MOVED
            },
            "a scale other than 1",
        ),
        (
            Stored {
                fuse: true,
                ..MOVED
            },
            "it fuses its copies",
        ),
        (
            Stored {
                objects: &["Cut", "Other"],
                ..MOVED
            },
            "it does not link one object",
        ),
        (
            Stored {
                objects: &["Other"],
                ..MOVED
            },
            "its shape or that of its source is not decoded",
        ),
    ];
    for (stored, cause) in cases {
        let (ir, messages) = decode(&stored);
        assert!(link(&ir).is_none(), "{cause}");
        assert!(
            matches!(messages.as_slice(), [message] if message.contains(cause)),
            "{cause}: {messages:?}"
        );
        assert!(matches!(
            copy(&ir).unwrap().definition.operation,
            FeatureOperation::Native { .. }
        ));
    }
}

/// The process states the clones of a CAM job.
#[test]
fn a_clone_with_a_path_resource_is_no_design_feature() {
    let (ir, messages) = decode(&Stored {
        more: r#"<Property name="PathResource" type="App::PropertyString"><String value="Model"/></Property>"#,
        ..MOVED
    });
    assert!(messages.is_empty(), "{messages:?}");
    assert!(copy(&ir).is_none());
}

#[test]
fn a_part_2d_object_python_clone_links_its_source() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2"><Object type="Part::Feature" name="Cut" id="1"/><Object type="Part::Part2DObjectPython" name="Copy" id="2"/></Objects>
<ObjectData Count="2">
<Object name="Cut"><Properties Count="1"><Property name="Shape" type="Part::PropertyPartShape"><Part file="Cut.Shape.brp"/></Property></Properties></Object>
<Object name="Copy"><Properties Count="6">
<Property name="Objects" type="App::PropertyLinkListGlobal"><LinkList count="1"><Link value="Cut"/></LinkList></Property>
<Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="100" Py="5" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property>
<Property name="Proxy" type="App::PropertyPythonObject"><Python value="IkNsb25lIg==" encoded="yes" module="draftobjects.clone" class="Clone"/></Property>
<Property name="Scale" type="App::PropertyVector"><PropertyVector valueX="1" valueY="1" valueZ="1"/></Property>
<Property name="Fuse" type="App::PropertyBool"><Bool value="false"/></Property>
<Property name="Shape" type="Part::PropertyPartShape"><Part file="Clone001.Shape.brp"/></Property>
</Properties></Object>
</ObjectData></Document>"#;
    let payloads = entry_payloads(CAM);
    let entry = |name: &str| payloads[name].as_slice();
    let decoded = decode_entries(&[
        ("Document.xml", document.as_bytes()),
        ("Cut.Shape.brp", entry("Cut.Shape.brp")),
        ("Clone001.Shape.brp", entry("Clone001.Shape.brp")),
    ])
    .unwrap();
    let ir = decoded.ir();
    assert_valid_document(ir);
    assert!(decoded.report().losses.iter().all(|loss| !matches!(
        loss.code.local_code(),
        "feature.clone-not-transferred" | "feature.native-kind-retained"
    )));
    assert!(link(ir).is_some());
}

#[test]
fn a_clone_with_empty_objects_and_a_shape_projects_as_a_stored_snapshot() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="Part::Part2DObjectPython" name="Copy" id="1"/></Objects>
<ObjectData Count="1">
<Object name="Copy"><Properties Count="4">
<Property name="Objects" type="App::PropertyLinkListGlobal"><LinkList count="0"/></Property>
<Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="100" Py="5" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property>
<Property name="Proxy" type="App::PropertyPythonObject"><Python value="IkNsb25lIg==" encoded="yes" module="draftobjects.clone" class="Clone"/></Property>
<Property name="Shape" type="Part::PropertyPartShape"><Part file="Clone001.Shape.brp"/></Property>
</Properties></Object>
</ObjectData></Document>"#;
    let payloads = entry_payloads(CAM);
    let entry = |name: &str| payloads[name].as_slice();
    let decoded = decode_entries(&[
        ("Document.xml", document.as_bytes()),
        ("Clone001.Shape.brp", entry("Clone001.Shape.brp")),
    ])
    .unwrap();
    let ir = decoded.ir();
    assert_valid_document(ir);
    assert!(decoded.report().losses.iter().all(|loss| !matches!(
        loss.code.local_code(),
        "feature.clone-not-transferred"
            | "feature.native-kind-retained"
            | "feature.native-value-omitted"
    )));
    assert!(matches!(
        &copy(ir).unwrap().definition.operation,
        FeatureOperation::Stored {
            origin: StoredOrigin::Base {},
            ..
        }
    ));
}
