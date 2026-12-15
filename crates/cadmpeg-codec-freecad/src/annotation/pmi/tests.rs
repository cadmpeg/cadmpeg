// SPDX-License-Identifier: Apache-2.0
//! Placement and meaning of `TechDraw` annotations.

#![allow(clippy::doc_markdown)]

use std::collections::BTreeSet;
use std::io::Cursor;
use std::num::NonZeroU32;

use cadmpeg_core::json;
use cadmpeg_core::serde_erase::json::{self as wire};
use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::design::parameter::Tolerance;
use cadmpeg_ir::pmi::{
    AngleSelection, MeasuredAlong, MeasuredIn, Placement, PmiAnnotation, PmiDimensionKind,
    PmiTarget, PresentationForm, TextAnchor,
};
use cadmpeg_ir::{Codec, DecodeOptions};

use crate::test_support::test_archive::{archive_entries, assert_valid_document};
use crate::test_support::{dimension, presentation};
use crate::FcstdCodec;

const EPS_SAME_POINT: f64 = 1.0e-12;

/// An object's type, name, and properties.
type Object<'a> = (&'a str, &'a str, Vec<String>);

fn property(name: &str, kind: &str, value: &str) -> String {
    format!(r#"<Property name="{name}" type="App::Property{kind}">{value}</Property>"#)
}

fn float(name: &str, kind: &str, value: f64) -> String {
    property(name, kind, &format!(r#"<Float value="{value}"/>"#))
}

fn boolean(name: &str, value: bool) -> String {
    property(name, "Bool", &format!(r#"<Bool value="{value}"/>"#))
}

fn text(name: &str, value: &str) -> String {
    property(name, "String", &format!(r#"<String value="{value}"/>"#))
}

fn selection(name: &str, index: u32) -> String {
    property(
        name,
        "Enumeration",
        &format!(r#"<Integer value="{index}"/>"#),
    )
}

fn link(name: &str, object: &str) -> String {
    property(name, "Link", &format!(r#"<Link value="{object}"/>"#))
}

fn links(name: &str, objects: &[&str]) -> String {
    let items = objects
        .iter()
        .map(|object| format!(r#"<Link value="{object}"/>"#))
        .collect::<Vec<_>>()
        .concat();
    let list = format!(r#"<LinkList count="{}">{items}</LinkList>"#, objects.len());
    property(name, "LinkList", &list)
}

fn selections(name: &str, selected: &[(&str, &str)]) -> String {
    let items = selected
        .iter()
        .map(|(object, sub)| format!(r#"<Link obj="{object}" sub="{sub}"/>"#))
        .collect::<Vec<_>>()
        .concat();
    let list = format!(
        r#"<LinkSubList count="{}">{items}</LinkSubList>"#,
        selected.len()
    );
    property(name, "LinkSubList", &list)
}

fn at(x: f64, y: f64) -> [String; 2] {
    [float("X", "Distance", x), float("Y", "Distance", y)]
}

/// A page at scale 4 that lists a view at scale 2, and `objects` after it.
fn decode_with(
    view: &[String],
    objects: Vec<Object<'_>>,
    entries: &[(&str, &[u8])],
) -> DecodeResult {
    decode_from("1.0R39109 (Git)", view, objects, entries)
}

fn decode_from(
    program: &str,
    view: &[String],
    objects: Vec<Object<'_>>,
    entries: &[(&str, &[u8])],
) -> DecodeResult {
    let mut listed = vec!["View"];
    listed.extend(objects.iter().map(|(_, name, _)| *name));
    let mut all = vec![
        (
            "TechDraw::DrawPage",
            "Page",
            vec![links("Views", &listed), float("Scale", "Float", 4.0)],
        ),
        (
            "TechDraw::DrawViewPart",
            "View",
            [
                at(50.0, 60.0).to_vec(),
                vec![float("Scale", "Float", 2.0)],
                view.to_vec(),
            ]
            .concat(),
        ),
    ];
    all.extend(objects);
    let count = all.len();
    let declared = all
        .iter()
        .map(|(kind, name, _)| format!(r#"<Object type="{kind}" name="{name}"/>"#))
        .collect::<Vec<_>>()
        .concat();
    let data = all
        .iter()
        .map(|(_, name, properties)| {
            format!(
                r#"<Object name="{name}"><Properties Count="{}">{}</Properties></Object>"#,
                properties.len(),
                properties.concat()
            )
        })
        .collect::<Vec<_>>()
        .concat();
    let document = format!(
        r#"<Document SchemaVersion="4" FileVersion="1" ProgramVersion="{program}"><Objects Count="{count}">{declared}</Objects><ObjectData Count="{count}">{data}</ObjectData></Document>"#
    );
    let mut archive = vec![("Document.xml", document.as_bytes())];
    archive.extend_from_slice(entries);
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive_entries(&archive)),
            &DecodeOptions::default(),
        )
        .expect("annotations");
    assert_valid_document(result.ir());
    result
}

fn decode(objects: Vec<Object<'_>>) -> DecodeResult {
    decode_with(&[], objects, &[])
}

fn placement(result: &DecodeResult, name: &str) -> serde_json::Value {
    wire::to_value(&presentation(result.ir(), name).1.placement).expect("placement")
}

fn form(result: &DecodeResult, name: &str) -> serde_json::Value {
    wire::to_value(&presentation(result.ir(), name).1.form).expect("form")
}

fn drawing_id(result: &DecodeResult, name: &str) -> cadmpeg_ir::drawings::DrawingId {
    result
        .ir()
        .model
        .drawings
        .iter()
        .find(|drawing| drawing.id.as_str().ends_with(&format!("#{name}:entity")))
        .unwrap_or_else(|| panic!("{name}"))
        .id
        .clone()
}

fn options(annotation: &PmiAnnotation) -> BTreeSet<&str> {
    annotation
        .native_options
        .keys()
        .map(|key| key.as_str().trim_start_matches("fcstd:"))
        .collect()
}

fn on_drawing(result: &DecodeResult, name: &str, at: [f64; 2]) -> serde_json::Value {
    json!({"kind": "drawing", "value": {"on": drawing_id(result, name).as_str(), "at": at}})
}

fn on_annotation(result: &DecodeResult, name: &str, at: Option<[f64; 2]>) -> serde_json::Value {
    let on = presentation(result.ir(), name).0.id.as_str();
    match at {
        Some(at) => json!({"kind": "annotation", "value": {"on": on, "at": at}}),
        None => json!({"kind": "annotation", "value": {"on": on}}),
    }
}

/// The stored position of a balloon is scaled by its view, and what it points
/// at is in the frame of the view.
#[test]
fn a_balloon_is_scaled_by_its_view_and_points_into_it() {
    for (view, scale) in [
        (vec![], 2.0),
        (vec![selection("ScaleType", 0)], 4.0),
        (vec![selection("ScaleType", 2)], 2.0),
    ] {
        let balloon = [
            at(7.0, -8.0).to_vec(),
            vec![
                float("OriginX", "Distance", 1.0),
                float("OriginY", "Distance", 2.0),
                link("SourceView", "View"),
                text("Text", "3"),
            ],
        ]
        .concat();
        let result = decode_with(
            &view,
            vec![("TechDraw::DrawViewBalloon", "Balloon", balloon)],
            &[],
        );
        assert_eq!(
            placement(&result, "Balloon"),
            on_drawing(&result, "View", [7.0 * scale, -8.0 * scale])
        );
        assert_eq!(
            form(&result, "Balloon"),
            json!({"kind": "balloon", "tip": [1.0, 2.0]})
        );
        assert!(presentation(result.ir(), "Balloon")
            .0
            .native_options
            .is_empty());
    }
}

/// `FreeCAD` before 1.0 draws the tip in the axes of the sheet.
#[test]
fn a_tip_in_a_turned_view_is_read_from_the_releases_that_turn_it() {
    for (program, degrees, tip) in [
        ("1.0R39109 (Git)", 90.0, true),
        ("26.3.0", 90.0, true),
        ("0.21R33771 (Git)", 0.0, true),
        ("0.21R33771 (Git)", 90.0, false),
        ("", 90.0, false),
    ] {
        let balloon = [
            at(7.0, -8.0).to_vec(),
            vec![
                float("OriginX", "Distance", 10.0),
                float("OriginY", "Distance", 0.0),
                link("SourceView", "View"),
            ],
        ]
        .concat();
        let result = decode_from(
            program,
            &[float("Rotation", "Angle", degrees)],
            vec![("TechDraw::DrawViewBalloon", "Balloon", balloon)],
            &[],
        );
        let (stated, kept) = if tip {
            (json!({"kind": "balloon", "tip": [10.0, 0.0]}), vec![])
        } else {
            (json!({"kind": "balloon"}), vec!["OriginX", "OriginY"])
        };
        assert_eq!(form(&result, "Balloon"), stated, "{program} {degrees}");
        assert_eq!(
            options(presentation(result.ir(), "Balloon").0),
            kept.into_iter().collect::<BTreeSet<_>>()
        );
    }
}

fn leader(rotation: f64, flags: [bool; 3], gui: &[u8]) -> DecodeResult {
    let [scalable, rotates, horizontal] = flags;
    leader_with(
        rotation,
        &[
            boolean("Scalable", scalable),
            boolean("RotatesWithParent", rotates),
            boolean("AutoHorizontal", horizontal),
        ],
        gui,
    )
}

fn leader_with(rotation: f64, flags: &[String], gui: &[u8]) -> DecodeResult {
    let mut points = 3_u32.to_le_bytes().to_vec();
    for value in [0.0, 0.0, 0.0, 6.0, 8.0, 0.0, 9.0, 12.0, 0.0_f64] {
        points.extend_from_slice(&value.to_le_bytes());
    }
    let properties = [
        at(3.0, 5.0).to_vec(),
        vec![
            link("LeaderParent", "View"),
            property("WayPoints", "VectorList", r#"<VectorList file="points"/>"#),
        ],
        flags.to_vec(),
    ]
    .concat();
    let mut entries = vec![("points", points.as_slice())];
    if !gui.is_empty() {
        entries.push(("GuiDocument.xml", gui));
    }
    decode_with(
        &[float("Rotation", "Angle", rotation)],
        vec![("TechDraw::DrawLeaderLine", "Leader", properties)],
        &entries,
    )
}

/// The path is on the sheet, measured from the view. The source stores it
/// from the attach point with y down.
#[test]
fn a_leader_path_follows_its_stored_flags() {
    for (rotation, flags, at, path) in [
        (
            0.0,
            [false, false, false],
            [6.0, 10.0],
            [[6.0, 10.0], [12.0, 2.0], [15.0, -2.0]],
        ),
        (
            0.0,
            [true, false, false],
            [6.0, 10.0],
            [[6.0, 10.0], [18.0, -6.0], [24.0, -14.0]],
        ),
        (
            0.0,
            [false, false, true],
            [6.0, 10.0],
            [[6.0, 10.0], [12.0, 2.0], [17.0, 2.0]],
        ),
        (
            90.0,
            [false, true, false],
            [-10.0, 6.0],
            [[-10.0, 6.0], [-2.0, 12.0], [2.0, 15.0]],
        ),
        (
            90.0,
            [false, false, false],
            [-10.0, 6.0],
            [[-10.0, 6.0], [-4.0, -2.0], [-1.0, -6.0]],
        ),
    ] {
        let result = leader(rotation, flags, b"");
        let Some(PresentationForm::Leader { path: stated }) =
            &presentation(result.ir(), "Leader").1.form
        else {
            panic!("leader")
        };
        let Some(Placement::Drawing {
            at: Some(point), ..
        }) = &presentation(result.ir(), "Leader").1.placement
        else {
            panic!("leader placement")
        };
        let close = |left: [f64; 2], right: [f64; 2]| {
            (left[0] - right[0]).hypot(left[1] - right[1]) < EPS_SAME_POINT
        };
        assert!(close(point.get(), at), "{flags:?} {point:?}");
        assert_eq!(stated.len(), path.len());
        for (stated, expected) in stated.iter().zip(path) {
            assert!(close(stated.get(), expected), "{flags:?} {stated:?}");
        }
        assert!(options(presentation(result.ir(), "Leader").0).is_empty());
    }
}

/// Where the shown path is not established, the stored one stays an option.
#[test]
fn a_leader_whose_path_is_not_established_states_its_place_only() {
    let pixels = br#"<Document SchemaVersion="1"><ViewProviderData Count="1"><ViewProvider name="Leader"><Properties Count="1"><Property name="UseOldCoords" type="App::PropertyBool"><Bool value="true"/></Property></Properties></ViewProvider></ViewProviderData><Camera settings=""/></Document>"#;
    for result in [
        leader(90.0, [false, true, true], b""),
        leader(0.0, [false, true, false], pixels),
    ] {
        assert_eq!(
            form(&result, "Leader"),
            json!({"kind": "leader", "path": []})
        );
        let (annotation, shown) = presentation(result.ir(), "Leader");
        assert!(matches!(
            shown.placement,
            Some(Placement::Drawing { at: Some(_), .. })
        ));
        assert_eq!(
            options(annotation),
            BTreeSet::from([
                "AutoHorizontal",
                "RotatesWithParent",
                "Scalable",
                "WayPoints"
            ])
        );
    }
}

/// `FreeCAD` before 1.0 stores no `RotatesWithParent`, and points in pixels.
#[test]
fn a_leader_of_an_older_release_states_its_place_only() {
    let old = [boolean("Scalable", false), boolean("AutoHorizontal", false)];
    let result = leader_with(0.0, &old, b"");
    assert_eq!(
        form(&result, "Leader"),
        json!({"kind": "leader", "path": []})
    );
    assert_eq!(
        placement(&result, "Leader"),
        on_drawing(&result, "View", [6.0, 10.0])
    );
    assert_eq!(
        options(presentation(result.ir(), "Leader").0),
        BTreeSet::from(["AutoHorizontal", "Scalable", "WayPoints"])
    );
}

/// Each chain of annotations is followed once, whatever its order.
#[test]
fn a_chain_of_annotations_reaches_the_page() {
    let names = (0..50).map(|index| format!("N{index}")).collect::<Vec<_>>();
    let notes = names.iter().enumerate().map(|(index, name)| {
        let on = names.get(index + 1).map_or("View", String::as_str);
        let properties = [at(1.0, 2.0).to_vec(), vec![link("AnnoParent", on)]].concat();
        ("TechDraw::DrawRichAnno", name.as_str(), properties)
    });
    let result = decode(notes.collect());
    assert_eq!(
        placement(&result, "N0"),
        on_annotation(&result, "N1", Some([1.0, 2.0]))
    );
    assert_eq!(
        placement(&result, "N49"),
        on_drawing(&result, "View", [1.0, 2.0])
    );
}

#[test]
fn an_annotation_is_placed_on_what_it_names() {
    let result = decode(vec![
        (
            "TechDraw::DrawViewBalloon",
            "Balloon",
            [at(1.0, 2.0).to_vec(), vec![link("SourceView", "View")]].concat(),
        ),
        (
            "TechDraw::DrawLeaderLine",
            "Leader",
            [at(3.0, 4.0).to_vec(), vec![link("LeaderParent", "View")]].concat(),
        ),
        (
            "TechDraw::DrawRichAnno",
            "OnLeader",
            [
                at(5.0, 6.0).to_vec(),
                vec![
                    link("AnnoParent", "Leader"),
                    text("AnnoText", "&lt;p&gt;A &lt;b&gt;B&lt;/b&gt;&lt;/p&gt;"),
                ],
            ]
            .concat(),
        ),
        (
            "TechDraw::DrawRichAnno",
            "OnBalloon",
            [at(7.0, 8.0).to_vec(), vec![link("AnnoParent", "Balloon")]].concat(),
        ),
        (
            "TechDraw::DrawWeldSymbol",
            "Weld",
            [at(9.0, 10.0).to_vec(), vec![link("Leader", "Leader")]].concat(),
        ),
        (
            "TechDraw::DrawViewImage",
            "Image",
            [
                at(11.0, 12.0).to_vec(),
                vec![link("Owner", "View"), float("Rotation", "Angle", 180.0)],
            ]
            .concat(),
        ),
        (
            "TechDraw::DrawRichAnno",
            "Alone",
            [at(13.0, 14.0).to_vec(), vec![link("AnnoParent", "")]].concat(),
        ),
        (
            "TechDraw::DrawRichAnno",
            "Left",
            [
                at(15.0, 16.0).to_vec(),
                vec![boolean("OriginCentered", false)],
            ]
            .concat(),
        ),
    ]);
    assert_eq!(
        placement(&result, "OnLeader"),
        on_annotation(&result, "Leader", Some([5.0, 6.0]))
    );
    let (annotation, rich) = presentation(result.ir(), "OnLeader");
    assert_eq!(rich.text.as_deref(), Some("A B"));
    assert!(annotation
        .source_settings
        .keys()
        .any(|key| key.as_str() == "fcstd:AnnoText"));
    // What a balloon holds is not drawn from its label.
    assert_eq!(
        placement(&result, "OnBalloon"),
        on_annotation(&result, "Balloon", None)
    );
    assert_eq!(
        options(presentation(result.ir(), "OnBalloon").0),
        BTreeSet::from(["X", "Y"])
    );
    assert_eq!(
        placement(&result, "Weld"),
        on_annotation(&result, "Leader", Some([9.0, 10.0]))
    );
    let mut image = on_drawing(&result, "View", [11.0, 12.0]);
    image["value"]["rotation"] = std::f64::consts::PI.into();
    assert_eq!(placement(&result, "Image"), image);
    assert_eq!(form(&result, "Image"), json!({"kind": "image"}));
    assert_eq!(
        placement(&result, "Alone"),
        on_drawing(&result, "Page", [13.0, 14.0])
    );
    assert_eq!(
        placement(&result, "Left"),
        json!({"kind": "drawing", "value": {"on": drawing_id(&result, "Page").as_str()}})
    );
    assert_eq!(
        options(presentation(result.ir(), "Left").0),
        BTreeSet::from(["OriginCentered", "X", "Y"])
    );
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|loss| loss.message.contains("the listed")));
}

#[test]
fn a_position_is_that_of_a_centre_by_kind() {
    let result = decode(vec![
        (
            "TechDraw::DrawViewAnnotation",
            "Note",
            [at(1.0, 2.0).to_vec(), vec![link("Owner", "View")]].concat(),
        ),
        (
            "TechDraw::DrawViewAnnotation",
            "Unplaced",
            vec![link("Owner", "View")],
        ),
        (
            "TechDraw::DrawLeaderLine",
            "Leader",
            [at(3.0, 4.0).to_vec(), vec![link("LeaderParent", "View")]].concat(),
        ),
    ]);
    let anchor = |name| presentation(result.ir(), name).1.anchor;
    assert_eq!(anchor("Note"), Some(TextAnchor::CENTER));
    assert_eq!(anchor("Unplaced"), None);
    assert_eq!(anchor("Leader"), None);
}

/// What turns with a symbol, where a weld symbol is, and what a text size is
/// depend on the release that wrote the document.
#[test]
fn a_release_that_draws_otherwise_states_no_position_or_height() {
    let stated = |program: &str| {
        let objects = vec![
            (
                "TechDraw::DrawViewSymbol",
                "Symbol",
                [
                    at(1.0, 2.0).to_vec(),
                    vec![link("Owner", "View"), float("Rotation", "Angle", 90.0)],
                ]
                .concat(),
            ),
            (
                "TechDraw::DrawViewAnnotation",
                "Note",
                [
                    at(5.0, 6.0).to_vec(),
                    vec![link("Owner", "Symbol"), float("TextSize", "Length", 3.5)],
                ]
                .concat(),
            ),
            (
                "TechDraw::DrawLeaderLine",
                "Leader",
                [at(3.0, 4.0).to_vec(), vec![link("LeaderParent", "View")]].concat(),
            ),
            (
                "TechDraw::DrawWeldSymbol",
                "Weld",
                [at(9.0, 10.0).to_vec(), vec![link("Leader", "Leader")]].concat(),
            ),
        ];
        let result = decode_from(program, &[], objects, &[]);
        let height = presentation(result.ir(), "Note").1.text_style.as_ref();
        let height = height.and_then(|style| style.height);
        let place = |name: &str, on: &str, at: [f64; 2]| {
            let kept = options(presentation(result.ir(), name).0).contains("X");
            let placed = placement(&result, name) == on_annotation(&result, on, Some(at));
            let unplaced = placement(&result, name) == on_annotation(&result, on, None);
            assert!(placed && !kept || unplaced && kept, "{program} {name}");
            placed
        };
        (
            height.map(cadmpeg_ir::scalar::PositiveLength::get),
            place("Note", "Symbol", [5.0, 6.0]),
            place("Weld", "Leader", [9.0, 10.0]),
        )
    };
    assert_eq!(stated("1.0R39109 (Git)"), (Some(3.5), true, true));
    assert_eq!(stated("0.21R33771 (Git)"), (Some(3.5), false, false));
    assert_eq!(stated("0.20R29177 (Git)"), (None, false, false));
}

/// A note, a rich annotation, a symbol, or a picture whose parent link names
/// no drawing record or annotation has its position read in the frame of the
/// page that lists it, with the loss that names that frame. With no parent
/// link, the page is its frame and no loss is charged.
#[test]
fn a_position_measured_from_a_missing_parent_is_read_on_the_page() {
    let kinds = [
        ("TechDraw::DrawViewAnnotation", "Owner", true),
        ("TechDraw::DrawRichAnno", "AnnoParent", false),
        ("TechDraw::DrawViewSymbol", "Owner", true),
        ("TechDraw::DrawViewImage", "Owner", true),
    ];
    let mut objects = Vec::new();
    let mut names = Vec::new();
    for (index, (kind, parent, turns)) in kinds.iter().enumerate() {
        let gone = format!("Gone{index}");
        let alone = format!("Alone{index}");
        let turned = if *turns {
            vec![float("Rotation", "Angle", 90.0)]
        } else {
            Vec::new()
        };
        objects.push((
            *kind,
            gone.clone(),
            [
                at(17.0, -9.0).to_vec(),
                vec![link(parent, "Deleted")],
                turned.clone(),
            ]
            .concat(),
        ));
        objects.push((
            *kind,
            alone.clone(),
            [at(17.0, -9.0).to_vec(), turned].concat(),
        ));
        names.push((*parent, *turns, gone, alone));
    }
    let result = decode(
        objects
            .iter()
            .map(|(kind, name, properties)| (*kind, name.as_str(), properties.clone()))
            .collect(),
    );
    let assumed = |name: &str| {
        result
            .report()
            .losses
            .iter()
            .filter(|loss| {
                loss.code.local_code() == "drawing.annotation-position-frame-assumed"
                    && loss
                        .message
                        .starts_with(&format!("{}:", crate::native::native_id("object", name)))
            })
            .count()
    };
    for (parent, turns, gone, alone) in &names {
        for name in [gone, alone] {
            let shown = placement(&result, name);
            assert_eq!(
                shown["value"]["on"],
                json!(drawing_id(&result, "Page").as_str()),
                "{name}"
            );
            assert_eq!(shown["value"]["at"], json!([17.0, -9.0]), "{name}");
            let rotation = shown["value"]["rotation"].as_f64();
            assert_eq!(rotation.is_some(), *turns, "{name}");
            if let Some(rotation) = rotation {
                assert!(
                    (rotation - std::f64::consts::FRAC_PI_2).abs() < 1e-12,
                    "{name}"
                );
            }
        }
        assert_eq!(assumed(gone.as_str()), 1, "{gone}");
        assert_eq!(assumed(alone.as_str()), 0, "{alone}");
        let kept = options(presentation(result.ir(), gone).0);
        assert!(kept.contains(parent), "{gone}");
        for name in ["X", "Y", "Rotation"] {
            assert!(!kept.contains(name), "{gone} {name}");
        }
    }
    let taxonomy = result
        .report()
        .losses
        .iter()
        .find(|loss| loss.code.local_code() == "drawing.annotation-position-frame-assumed")
        .map(|loss| loss.code.taxonomy());
    assert_eq!(
        taxonomy,
        Some(cadmpeg_ir::report::loss::LossTaxonomy::DecodeDiagnostic)
    );
}

/// Two annotations that hold each other reach no sheet: the page lists them.
#[test]
fn a_cycle_of_parents_is_placed_on_the_page() {
    let note = |parent| vec![link("AnnoParent", parent)];
    let result = decode(vec![
        ("TechDraw::DrawRichAnno", "First", note("Second")),
        ("TechDraw::DrawRichAnno", "Second", note("First")),
    ]);
    for name in ["First", "Second"] {
        assert_eq!(
            placement(&result, name),
            json!({"kind": "drawing", "value": {"on": drawing_id(&result, "Page").as_str()}})
        );
        assert_eq!(
            options(presentation(result.ir(), name).0),
            BTreeSet::from(["AnnoParent"])
        );
    }
}

fn measure(kind: &str, properties: Vec<String>) -> DecodeResult {
    let properties = [
        vec![selections("References2D", &[("View", "Edge1")])],
        properties,
    ]
    .concat();
    decode(vec![(kind, "Dim", properties)])
}

const PLAIN: &str = "TechDraw::DrawViewDimension";
const EXTENT: &str = "TechDraw::DrawViewDimExtent";
const LANDMARK: &str = "TechDraw::LandmarkDimension";

#[test]
fn a_dimension_states_what_it_measures_and_where() {
    let view = |result: &DecodeResult| Some(MeasuredIn::View(drawing_id(result, "View")));
    let linear = measure(
        PLAIN,
        vec![selection("Type", 2), selection("MeasureType", 1)],
    );
    let (_, stated) = dimension(linear.ir(), "Dim");
    assert_eq!(stated.dimension, PmiDimensionKind::Linear);
    assert_eq!(stated.measured, view(&linear));
    assert_eq!(stated.along, Some(MeasuredAlong::SheetY));

    // A full length is measured in the model, where the sheet has no axis.
    let full = measure(
        PLAIN,
        vec![selection("Type", 2), selection("MeasureType", 0)],
    );
    let (annotation, stated) = dimension(full.ir(), "Dim");
    assert_eq!(stated.measured, Some(MeasuredIn::Model));
    assert_eq!(stated.along, None);
    assert_eq!(options(annotation), BTreeSet::from(["Type"]));

    for (direction, along, kept) in [
        (0, Some(MeasuredAlong::SheetX), vec![]),
        (1, Some(MeasuredAlong::SheetY), vec![]),
        (2, None, vec!["DirExtent"]),
    ] {
        let value = format!(r#"<Integer value="{direction}"/>"#);
        let extent = measure(
            EXTENT,
            vec![
                property("DirExtent", "Integer", &value),
                selection("MeasureType", 1),
            ],
        );
        let (annotation, stated) = dimension(extent.ir(), "Dim");
        assert_eq!(stated.dimension, PmiDimensionKind::Extent);
        assert_eq!(stated.along, along);
        assert_eq!(
            options(annotation),
            kept.into_iter().collect::<BTreeSet<_>>()
        );
    }

    let landmark = measure(
        LANDMARK,
        vec![selection("Type", 0), selection("MeasureType", 1)],
    );
    let (annotation, stated) = dimension(landmark.ir(), "Dim");
    assert_eq!(stated.measured, view(&landmark));
    assert!(annotation.native_options.is_empty());

    let area = measure(
        PLAIN,
        vec![selection("Type", 8), boolean("UseActualArea", true)],
    );
    assert_eq!(
        dimension(area.ir(), "Dim").1.dimension,
        PmiDimensionKind::Area {
            holes_excluded: Some(true)
        }
    );
}

/// Every property that the annotation reader reads, with another type.
#[test]
fn a_property_of_another_type_refuses_no_document() {
    const NAMES: &[&str] = &[
        "AngleOverride",
        "AnnoParent",
        "AnnoText",
        "Arbitrary",
        "ArbitraryTolerances",
        "AutoHorizontal",
        "BasePosition",
        "BoxCorners",
        "Caption",
        "DirExtent",
        "EqualTolerance",
        "ExtensionAngle",
        "Font",
        "FormatSpec",
        "FormatSpecOverTolerance",
        "FormatSpecUnderTolerance",
        "Inverted",
        "LabelText",
        "Leader",
        "LeaderParent",
        "LineAngle",
        "LockPosition",
        "MeasureType",
        "OriginCentered",
        "OriginX",
        "OriginY",
        "OverTolerance",
        "Owner",
        "Position",
        "References2D",
        "References3D",
        "Rotation",
        "RotatesWithParent",
        "Scalable",
        "Scale",
        "ScaleType",
        "ShowUnits",
        "SourceView",
        "TailText",
        "Text",
        "TextPosition",
        "TextSize",
        "TheoreticalExact",
        "Type",
        "UnderTolerance",
        "UseActualArea",
        "Visibility",
        "WayPoints",
        "X",
        "Y",
    ];
    for name in NAMES {
        let other = || property(name, "ColorList", r#"<ColorList file=""/>"#);
        let integer = || property(name, "Percent", r#"<Integer value="1"/>"#);
        for stored in [other(), integer()] {
            for (kind, on) in [
                (PLAIN, "References2D"),
                (EXTENT, "References2D"),
                (LANDMARK, "References2D"),
                ("TechDraw::DrawLeaderLine", "LeaderParent"),
                ("TechDraw::DrawViewBalloon", "SourceView"),
                ("TechDraw::DrawRichAnno", "AnnoParent"),
                ("TechDraw::DrawWeldSymbol", "Leader"),
                ("TechDraw::DrawViewAnnotation", "Owner"),
                ("App::Annotation", "Owner"),
                ("App::AnnotationLabel", "Owner"),
            ] {
                let parent = if on == "References2D" {
                    selections(on, &[("View", "Edge1")])
                } else {
                    link(on, "View")
                };
                let mut properties = vec![stored.clone()];
                if on != *name {
                    properties.push(parent);
                }
                for (coordinate, value) in [("X", 1.0), ("Y", 2.0)] {
                    if coordinate != *name {
                        properties.push(float(coordinate, "Distance", value));
                    }
                }
                let result = decode(vec![(kind, "Note", properties)]);
                let stated = |annotation: &PmiAnnotation| {
                    let key = format!("fcstd:{name}");
                    annotation
                        .native_options
                        .keys()
                        .chain(annotation.source_settings.keys())
                        .any(|stated| stated.as_str() == key)
                };
                let kept = result.ir().model.pmi.iter().any(stated);
                let charged = result
                    .report()
                    .losses
                    .iter()
                    .any(|loss| loss.message.contains(name));
                let read = (kind, *name) == (EXTENT, "DirExtent") && stored.contains("Integer");
                assert!(kept || charged || read, "{kind} {stored}");
            }
        }
    }
}

#[test]
fn an_inverted_angle_is_the_large_one_and_other_dimensions_are_negated() {
    for (kind, selected, negated) in [
        (6, Some(AngleSelection::Large), None),
        (1, None, Some(true)),
    ] {
        let result = measure(
            PLAIN,
            vec![selection("Type", kind), boolean("Inverted", true)],
        );
        assert_eq!(dimension(result.ir(), "Dim").1.angle_selection, selected);
        let Some(PresentationForm::Dimension(display)) = &presentation(result.ir(), "Dim").1.form
        else {
            panic!("dimension display")
        };
        assert_eq!(display.negated, negated);
    }
}

#[test]
fn each_of_two_references_is_a_side_of_a_distance() {
    let sides = |kind, references: &[(&str, &str)]| {
        let properties = vec![
            selections("References2D", references),
            selection("Type", kind),
        ];
        let result = decode(vec![(PLAIN, "Dim", properties)]);
        dimension(result.ir(), "Dim").1.first_side
    };
    let two: &[_] = &[("View", "Vertex0"), ("View", "Vertex1")];
    assert_eq!(sides(0, two), NonZeroU32::new(1));
    assert_eq!(sides(6, two), NonZeroU32::new(1));
    assert_eq!(sides(4, two), None);
    assert_eq!(sides(0, &[("View", "Edge1")]), None);
    let three: &[_] = &[
        ("View", "Vertex0"),
        ("View", "Vertex1"),
        ("View", "Vertex2"),
    ];
    assert_eq!(sides(7, three), None);
}

#[test]
fn a_dimension_states_the_tolerance_it_shows() {
    let deviation = |name, value| float(name, "QuantityConstraint", value);
    let equal = measure(
        PLAIN,
        vec![
            selection("Type", 0),
            boolean("EqualTolerance", true),
            deviation("OverTolerance", 0.25),
            deviation("UnderTolerance", -0.25),
        ],
    );
    let (annotation, stated) = dimension(equal.ir(), "Dim");
    assert_eq!(
        wire::to_value(&stated.tolerance).expect("tolerance"),
        json!({"kind": "deviations", "value": {"lower": -0.25, "upper": 0.25}})
    );
    assert!(annotation.native_options.is_empty());

    for older in ["Float", "Quantity"] {
        let old = measure(
            PLAIN,
            vec![
                selection("Type", 0),
                float("OverTolerance", older, 0.25),
                float("UnderTolerance", older, -0.25),
            ],
        );
        assert_eq!(dimension(old.ir(), "Dim").1.tolerance, stated.tolerance);
    }

    let angle = measure(
        PLAIN,
        vec![
            selection("Type", 6),
            deviation("OverTolerance", 180.0),
            deviation("UnderTolerance", -90.0),
        ],
    );
    let pi = std::f64::consts::PI;
    assert_eq!(
        wire::to_value(&dimension(angle.ir(), "Dim").1.tolerance).expect("tolerance"),
        json!({"kind": "deviations", "value": {"lower": -pi / 2.0, "upper": pi}})
    );

    let basic = measure(
        PLAIN,
        vec![
            selection("Type", 0),
            boolean("TheoreticalExact", true),
            boolean("EqualTolerance", false),
            deviation("OverTolerance", 0.25),
            deviation("UnderTolerance", 0.0),
        ],
    );
    let (annotation, stated) = dimension(basic.ir(), "Dim");
    assert_eq!(stated.tolerance, Some(Tolerance::Basic));
    assert_eq!(
        options(annotation),
        BTreeSet::from(["EqualTolerance", "OverTolerance"])
    );
}

#[test]
fn a_dimension_states_its_own_line_directions() {
    let angles = |kind| {
        measure(
            PLAIN,
            vec![
                selection("Type", kind),
                boolean("AngleOverride", true),
                float("LineAngle", "Angle", 90.0),
                float("ExtensionAngle", "Angle", 0.0),
            ],
        )
    };
    let distance = angles(0);
    assert_eq!(
        form(&distance, "Dim")["line_directions"],
        json!({"dimension_line": std::f64::consts::FRAC_PI_2, "extension_lines": 0.0})
    );
    // An angle has no straight dimension line.
    let angle = angles(6);
    assert_eq!(
        form(&angle, "Dim"),
        json!({"kind": "dimension", "anchors": []})
    );
    assert_eq!(
        options(presentation(angle.ir(), "Dim").0),
        BTreeSet::from(["AngleOverride"])
    );
}

#[test]
fn a_dimension_measures_the_model_where_it_references_it() {
    let result = decode(vec![
        ("Part::Feature", "Body", vec![]),
        (
            PLAIN,
            "Dim",
            vec![
                selection("Type", 0),
                selections("References2D", &[("View", "Edge1")]),
                selections("References3D", &[("Body", "Edge2"), ("Body", "Edge3")]),
            ],
        ),
    ]);
    let (annotation, _) = dimension(result.ir(), "Dim");
    assert_eq!(annotation.targets.len(), 2);
    assert!(annotation
        .targets
        .iter()
        .all(|target| matches!(target.entity, PmiTarget::Unresolved { .. })));
    // The elements of the view are the same references, projected.
    assert_eq!(options(annotation), BTreeSet::from(["References2D"]));
}

#[test]
fn a_second_link_to_a_view_is_stated_or_named() {
    let measured = |kind, solid: &[(&str, &str)]| {
        decode(vec![
            ("Part::Feature", "Body", vec![]),
            (
                kind,
                "Dim",
                vec![
                    selection("Type", 0),
                    selections("References2D", &[("View", ""), ("View", "")]),
                    selections("References3D", solid),
                ],
            ),
        ])
    };
    let solid = measured(PLAIN, &[("Body", "Edge2")]);
    let (annotation, _) = dimension(solid.ir(), "Dim");
    assert_eq!(options(annotation), BTreeSet::from(["References2D"]));

    let extent = measured(EXTENT, &[]);
    assert_eq!(dimension(extent.ir(), "Dim").0.targets.len(), 2);

    let flat = measured(PLAIN, &[]);
    assert!(flat
        .report()
        .losses
        .iter()
        .any(|loss| loss.message.contains("References2D")));
}

#[test]
fn an_included_file_that_is_missing_is_named() {
    for (stored, named) in [
        (r#"file="""#, false),
        (r#"file="gone.png""#, true),
        (r#"data="a.png""#, true),
    ] {
        let file = format!("<FileIncluded {stored}/>");
        let image = property("ImageIncluded", "FileIncluded", &file);
        let result = decode(vec![("TechDraw::DrawViewImage", "Note", vec![image])]);
        let mut losses = result.report().losses.iter();
        assert_eq!(
            losses.any(|loss| loss.message.contains("ImageIncluded")),
            named,
            "{stored}"
        );
    }
}
