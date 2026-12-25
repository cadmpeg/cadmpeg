// SPDX-License-Identifier: Apache-2.0
//! One test for each step of the display precedence of `freecad_fcstd` §11.

use cadmpeg_ir::appearance::AppearanceTarget;
use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::design::selection::{OccurrencePath, PathStep, StepRef};
use cadmpeg_ir::ids::OccurrenceId;
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::topology::Color;

use crate::test_support::test_archive::{assert_valid_document, decode_entries, entry_payloads};

const GUI_MODEL: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../corpus/freecad_fcstd/fixtures/gui_appearance.FCStd"
));

/// An `App::Part` that holds one shape, and a link to that shape.
const DOCUMENT: &str = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="3"><Object type="App::Part" name="Part"/><Object type="Part::Feature" name="Original"/><Object type="App::Link" name="Link"/></Objects>
<ObjectData Count="3">
<Object name="Part"><Properties Count="2"><Property name="Group" type="App::PropertyLinkList"><LinkList count="1"><Link value="Original"/></LinkList></Property>PART</Properties></Object>
<Object name="Original"><Properties Count="3"><Property name="Shape" type="Part::PropertyPartShape"><Part file="shape"/></Property><Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property>ORIGINAL</Properties></Object>
<Object name="Link"><Properties Count="1"><Property name="LinkedObject" type="App::PropertyXLink"><XLink file="" name="Original"/></Property></Properties></Object>
</ObjectData></Document>"#;

const RED: &str = r#"<Property name="ShapeColor" type="App::PropertyColor"><PropertyColor value="4278190335"/></Property>"#;
const GREEN_FACES: &str = r#"<Property name="DiffuseColor" type="App::PropertyColorList"><ColorList file="faces"/></Property>"#;
const BLUE_LINK: &str = r#"<Property name="OverrideMaterial" type="App::PropertyBool"><Bool value="true"/></Property><Property name="ShapeMaterial" type="App::PropertyMaterial"><PropertyMaterial ambientColor="255" diffuseColor="65535" specularColor="255" emissiveColor="255" shininess="0.5" transparency="0"/></Property>"#;

fn visibility(visible: bool) -> String {
    format!(
        r#"<Property name="Visibility" type="App::PropertyBool"><Bool value="{visible}"/></Property>"#
    )
}

/// The document with the application visibility of the part and of the shape.
fn document(part: bool, original: bool) -> String {
    DOCUMENT
        .replace("PART", &visibility(part))
        .replace("ORIGINAL", &visibility(original))
}

fn decode(document: &str, providers: &[(&str, &str)]) -> DecodeResult {
    let shape = &entry_payloads(GUI_MODEL)["ColoredModel.Shape.brp"];
    let mut faces = 1_u32.to_le_bytes().to_vec();
    faces.extend_from_slice(&0x00ff_00ff_u32.to_le_bytes());
    let mut entries = vec![
        ("Document.xml", document.as_bytes()),
        ("shape", shape.as_slice()),
        ("faces", faces.as_slice()),
    ];
    let views = providers
        .iter()
        .map(|(name, properties)| {
            format!(
                r#"<ViewProvider name="{name}"><Properties Count="{}">{properties}</Properties></ViewProvider>"#,
                properties.matches("<Property name=").count()
            )
        })
        .collect::<Vec<_>>()
        .concat();
    let gui = format!(
        r#"<Document SchemaVersion="1"><ViewProviderData Count="{}">{views}</ViewProviderData><Camera settings=""/></Document>"#,
        providers.len()
    );
    if !providers.is_empty() {
        entries.push(("GuiDocument.xml", gui.as_bytes()));
    }
    let decoded = decode_entries(&entries).unwrap();
    assert_valid_document(decoded.ir());
    decoded
}

fn occurrence(decoded: &DecodeResult, object: &str) -> OccurrenceId {
    decoded
        .ir()
        .model
        .occurrences
        .iter()
        .find(|occurrence| {
            occurrence
                .native_ref
                .as_ref()
                .is_some_and(|id| id.as_str().ends_with(&format!("#{object}")))
        })
        .unwrap()
        .id
        .clone()
}

/// The first face, or the body, along the occurrences of `path`.
fn target(decoded: &DecodeResult, face: bool, path: &[&str]) -> InstanceTarget<AppearanceTarget> {
    let geometry = &decoded.ir().geometry;
    InstanceTarget {
        entity: if face {
            AppearanceTarget::Face(geometry.faces[0].id.clone())
        } else {
            AppearanceTarget::Body(geometry.bodies[0].id.clone())
        },
        path: (!path.is_empty()).then(|| {
            OccurrencePath(
                path.iter()
                    .map(|object| PathStep {
                        occurrence: StepRef::Occurrence(occurrence(decoded, object)),
                        configuration: None,
                    })
                    .collect(),
            )
        }),
        state: None,
    }
}

fn color(decoded: &DecodeResult, face: bool, path: &[&str]) -> Option<Color> {
    decoded
        .ir()
        .effective_display_color(&target(decoded, face, path))
        .unwrap()
}

fn shown(decoded: &DecodeResult, path: &[&str]) -> bool {
    decoded
        .ir()
        .effective_visibility(&target(decoded, false, path))
        .unwrap()
}

fn rgb(red: u8, green: u8, blue: u8) -> Color {
    Color::from_rgba8(red, green, blue, 0xff)
}

#[test]
fn a_link_material_holds_over_the_faces_of_the_linked_shape() {
    let original = format!("{RED}{GREEN_FACES}");
    let decoded = decode(
        &document(true, true),
        &[("Original", &original), ("Link", BLUE_LINK)],
    );
    for face in [true, false] {
        assert_eq!(color(&decoded, face, &["Link"]), Some(rgb(0, 0, 0xff)));
    }
    assert_eq!(
        color(&decoded, true, &["Part", "Original"]),
        Some(rgb(0, 0xff, 0))
    );
}

#[test]
fn a_face_color_holds_over_the_color_of_the_shape() {
    let original = format!("{RED}{GREEN_FACES}");
    let decoded = decode(&document(true, true), &[("Original", &original)]);
    assert_eq!(color(&decoded, true, &[]), Some(rgb(0, 0xff, 0)));
    assert_eq!(color(&decoded, false, &[]), Some(rgb(0xff, 0, 0)));
}

#[test]
fn a_face_without_its_own_color_takes_the_color_of_the_shape() {
    let decoded = decode(&document(true, true), &[("Original", RED)]);
    for path in [&[][..], &["Link"], &["Part", "Original"]] {
        assert_eq!(color(&decoded, true, path), Some(rgb(0xff, 0, 0)));
    }
}

#[test]
fn a_hidden_container_hides_what_it_places_and_not_a_link_elsewhere() {
    let decoded = decode(
        &document(true, true),
        &[
            ("Part", &visibility(false)),
            ("Original", &visibility(true)),
        ],
    );
    assert!(!shown(&decoded, &["Part", "Original"]));
    assert!(shown(&decoded, &["Link"]));
}

#[test]
fn a_hidden_shape_is_shown_by_a_link_that_is_not_hidden() {
    let decoded = decode(
        &document(true, true),
        &[
            ("Original", &visibility(false)),
            ("Link", &visibility(true)),
        ],
    );
    assert!(!shown(&decoded, &["Part", "Original"]));
    assert!(shown(&decoded, &["Link"]));
}

#[test]
fn the_visibility_of_the_object_holds_where_no_view_provider_states_one() {
    let decoded = decode(&document(false, true), &[]);
    assert!(!shown(&decoded, &["Part", "Original"]));
    assert!(shown(&decoded, &["Link"]));

    let decoded = decode(&document(true, false), &[("Part", &visibility(true))]);
    assert!(!shown(&decoded, &["Part", "Original"]));
    assert!(shown(&decoded, &["Link"]));
}

#[test]
fn the_view_provider_visibility_holds_over_that_of_the_object() {
    let decoded = decode(
        &document(false, false),
        &[("Part", &visibility(true)), ("Original", &visibility(true))],
    );
    assert!(shown(&decoded, &["Part", "Original"]));
}
