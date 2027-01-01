// SPDX-License-Identifier: Apache-2.0
//! Mirrored sketch texts.

use super::*;
use cadmpeg_f3d_native::records::sketch_geometry::SketchText as Record;
use cadmpeg_ir::design::ops::sketch::{PlanarCurve, TextContent, TextMirror};

/// The record `label` of the text fixtures: `synthetic-text-0` is plain,
/// `-4` has a horizontal flip, `-5` has a vertical flip, and `-1` is a
/// `txt_tag` record.
fn fixture(label: &str) -> Record {
    crate::test_support::sketch_text::text_fixture_records()
        .iter()
        .find(|case| case.label == label)
        .unwrap()
        .decode()
}

fn turned_over(mut text: Record, anchor: [f64; 2], rotation: f64, vertical: u32) -> Record {
    let SketchTextLayout::TextexTag {
        placement: Some(placement),
        alignment: Some(alignment),
        ..
    } = &mut text.layout
    else {
        panic!("a placed textex_tag text")
    };
    placement.anchor =
        cadmpeg_ir::scalar::FinitePoint2::new(Point2::new(anchor[0], anchor[1])).unwrap();
    placement.rotation = Angle::new(rotation).unwrap();
    placement.turned_over = true;
    alignment.vertical = vertical;
    text
}

struct Lowered {
    form: EntityForm<Planar>,
    anchor: Option<Point2>,
    assumed: bool,
    native: bool,
}

impl Lowered {
    fn text(&self) -> &TextContent {
        let EntityForm::Text(text) = &self.form else {
            panic!("a typed text: {:?}", self.form)
        };
        assert!(!self.native);
        &text.text
    }

    fn refused(&self) -> bool {
        self.native && self.anchor.is_none() && matches!(self.form, EntityForm::Native(_))
    }
}

/// The neutral entity of `text` in a frame with the corners `corners`.
fn lowered(text: Record, corners: &[[f64; 2]]) -> Lowered {
    let mut model = model();
    model.entities = vec![drawn("text", Some(SketchGeometry::Text(Box::new(text))))];
    model.constraints = Vec::new();
    let next = corners.iter().cycle().skip(1);
    for (side, (from, to)) in corners.iter().zip(next).enumerate() {
        model.entities.push(drawn(
            &format!("side{side}"),
            SketchGeometry::line(Point2::new(from[0], from[1]), Point2::new(to[0], to[1])),
        ));
    }
    if !corners.is_empty() {
        model.constraints.push(related(
            "frame",
            SketchConstraintDefinition::TextFrame {
                text: eid("text"),
                frame: (0..corners.len())
                    .map(|side| eid(&format!("side{side}")))
                    .collect(),
            },
        ));
    }
    let (out, losses) = restated(&model, &NO_INCIDENCE);
    let row = out.entities.iter().find(|e| e.id == eid("text")).unwrap();
    let EntityDefinition::Defined { form, .. } = &row.definition else {
        panic!("a defined text")
    };
    let anchor = out.entities.iter().find_map(|candidate| {
        let EntityDefinition::Free(PlanarCurve::Point(at)) = &candidate.definition else {
            return None;
        };
        (candidate.roles == [role("text", DefiningRole::Anchor)]).then(|| at.get())
    });
    let charged = |code| names(&losses, code, &entity("text"));
    Lowered {
        form: form.as_ref().clone(),
        anchor,
        assumed: charged(F3dLossCode::SketchTextAlignmentAssumed),
        native: charged(F3dLossCode::DesignSketchEntityNative),
    }
}

#[track_caller]
fn stands_at(lowered: &Lowered, at: [f64; 2]) {
    let found = lowered.anchor.expect("an anchor");
    assert!(
        (found.u - at[0]).hypot(found.v - at[1]) < 1.0e-9,
        "{found:?}"
    );
}

const FRAME: [[f64; 2]; 4] = [[3.0, 5.0], [33.0, 5.0], [33.0, 17.0], [3.0, 17.0]];

#[test]
fn each_flip_of_a_text_states_its_mirror_and_keeps_the_anchor_and_the_alignment() {
    for (label, mirror) in [
        ("synthetic-text-0", None),
        ("synthetic-text-4", Some(TextMirror::Horizontal)),
        ("synthetic-text-5", Some(TextMirror::Vertical)),
    ] {
        let lowered = lowered(fixture(label), &[]);
        let text = lowered.text();
        assert_eq!(text.mirror, mirror, "{label}");
        assert_eq!(text.horizontal, Some(TextAlign::Start), "{label}");
        assert_eq!(text.vertical, Some(TextAlign::End), "{label}");
        stands_at(&lowered, [0.0, 0.0]);
        assert!(!lowered.assumed, "{label}");
    }
}

#[test]
fn a_turned_over_text_toggles_the_vertical_mirror_and_starts_at_the_other_corner() {
    for (label, mirror) in [
        ("synthetic-text-0", Some(TextMirror::Vertical)),
        ("synthetic-text-4", Some(TextMirror::Both)),
        ("synthetic-text-5", None),
    ] {
        let lowered = lowered(turned_over(fixture(label), [3.0, 17.0], 0.0, 3), &FRAME);
        assert_eq!(lowered.text().mirror, mirror, "{label}");
        assert_eq!(lowered.text().vertical, Some(TextAlign::Center), "{label}");
        stands_at(&lowered, [3.0, 5.0]);
        assert!(!lowered.assumed, "{label}");
    }
}

#[test]
fn a_turned_over_text_exchanges_its_top_and_its_bottom_with_a_loss() {
    for (stored, stated) in [(1, TextAlign::Start), (2, TextAlign::End)] {
        let text = turned_over(fixture("synthetic-text-0"), [3.0, 17.0], 0.0, stored);
        let lowered = lowered(text, &FRAME);
        assert_eq!(lowered.text().vertical, Some(stated));
        assert_eq!(lowered.text().horizontal, Some(TextAlign::Start));
        assert!(lowered.assumed);
    }
}

#[test]
fn a_turned_over_text_starts_along_its_rotated_axes() {
    let quarter = std::f64::consts::FRAC_PI_2;
    let text = turned_over(fixture("synthetic-text-0"), [3.0, 5.0], quarter, 3);
    let lowered = lowered(text, &FRAME);
    assert_eq!(
        lowered.text().angle,
        Some(Dimension::Literal(Angle::new(quarter).unwrap()))
    );
    stands_at(&lowered, [33.0, 5.0]);
}

#[test]
fn a_turned_over_text_without_a_frame_at_its_anchor_stays_native() {
    let text = || turned_over(fixture("synthetic-text-0"), [3.0, 17.0], 0.0, 3);
    assert!(lowered(text(), &[]).refused());
    assert!(lowered(text(), &FRAME.map(|[u, v]| [u, v + 1.0])).refused());
    assert!(lowered(text(), &FRAME.map(|[u, v]| [u + 1.0, v])).refused());
}

#[test]
fn a_mirrored_text_of_several_lines_stays_native() {
    let several = |label: &str| {
        let mut text = fixture(label);
        text.text = "A\nB".to_owned();
        text
    };
    assert_eq!(
        lowered(several("synthetic-text-0"), &[]).text().mirror,
        None
    );
    for label in ["synthetic-text-4", "synthetic-text-5"] {
        assert!(lowered(several(label), &[]).refused(), "{label}");
    }
    let turned = turned_over(several("synthetic-text-5"), [3.0, 17.0], 0.0, 3);
    assert!(lowered(turned, &FRAME).refused());
}

#[test]
fn a_mirrored_text_along_a_path_stays_native() {
    for (label, native) in [("synthetic-text-0", false), ("synthetic-text-4", true)] {
        let mut text = fixture(label);
        let SketchTextLayout::TextexTag { placement, .. } = &mut text.layout else {
            panic!("a textex_tag text")
        };
        *placement = None;
        let mut model = model();
        model.entities = vec![
            drawn("line", line_to(30.0)),
            drawn("text", Some(SketchGeometry::Text(Box::new(text)))),
        ];
        model.constraints = vec![related(
            "path",
            SketchConstraintDefinition::TextPath {
                text: eid("text"),
                path: eid("line"),
                glyph_transforms: vec![Transform::identity()],
            },
        )];
        let (_, losses) = restated(&model, &NO_INCIDENCE);
        assert_eq!(
            names(
                &losses,
                F3dLossCode::DesignSketchEntityNative,
                &entity("text")
            ),
            native,
            "{label}"
        );
    }
}

#[test]
fn a_flipped_text_without_an_alignment_ends_at_its_anchor_with_a_loss() {
    /// The bytes from the first Boolean after the height to the text string.
    const FLIP_BEFORE_TEXT: usize = 2 + 16 + 11;
    let plain = fixture("synthetic-text-1");
    let mut raw = plain.raw_bytes.iter().copied().collect::<Vec<_>>();
    let mut content = Vec::new();
    crate::test_support::lp_utf16(&mut content, &plain.text);
    let at = raw
        .windows(content.len())
        .position(|window| window == content)
        .expect("the text string");
    raw[at - FLIP_BEFORE_TEXT] = 1;
    let flipped = Record {
        raw_bytes: raw.into(),
        ..plain.clone()
    };
    for (text, mirror, horizontal) in [
        (plain, None, None),
        (flipped, Some(TextMirror::Horizontal), Some(TextAlign::End)),
    ] {
        let lowered = lowered(text, &[]);
        assert_eq!(lowered.text().mirror, mirror);
        assert_eq!(lowered.text().horizontal, horizontal);
        assert_eq!(lowered.assumed, mirror.is_some());
        stands_at(&lowered, [0.0, 0.0]);
    }
}

#[test]
fn a_text_states_its_content_where_the_parameter_of_its_content_owner_holds_it() {
    const CONTENT_OWNER: u32 = 53;
    let text_parameter = |key: &str, value: crate::design::parameters::Value| Parameter {
        value,
        ..super::super::super::tests::parameter(key, Some(OWNER), "'quoted'", "", 0.0)
    };
    let held = |text: &str| crate::design::parameters::Value::Text(text.to_owned());
    let number = crate::design::parameters::Value::Number {
        value: cadmpeg_ir::scalar::FiniteReal::new(8.0).unwrap(),
        unit: None,
    };
    let read = |stated: &[Parameter], owner: u32| {
        let mut text = fixture("synthetic-text-0");
        text.id = format!("{STREAM}:sketch-text#20");
        text.text = "8".to_owned();
        let SketchTextLayout::TextexTag {
            second_reference, ..
        } = &mut text.layout
        else {
            panic!("a textex_tag text")
        };
        *second_reference = Some(CONTENT_OWNER);
        let mut model = model();
        model.entities = vec![drawn("text", Some(SketchGeometry::Text(Box::new(text))))];
        model.constraints = Vec::new();
        let places = stated
            .iter()
            .map(|parameter| {
                let place = OwnerPlace {
                    list: (STREAM.to_owned(), 20),
                    ordinal: 0,
                    owner_index: owner,
                    evaluated: cadmpeg_ir::scalar::FiniteReal::new(0.0).unwrap(),
                };
                (parameter.record.clone(), place)
            })
            .collect();
        let records = super::super::Records::new(&model, stated, &places, &mut Vec::new());
        let unordered = BTreeSet::new();
        let mut scope = scope(&model, &unordered, &[]);
        scope.records = &records;
        let mut out = super::super::Sketches::default();
        let mut losses = Vec::new();
        super::super::project(
            &scope,
            &mut [unresolved_sketch(OWNER)],
            &mut out,
            &mut losses,
        )
        .unwrap();
        let charged = |code| names(&losses, code, &entity("text"));
        let row = out.entities.iter().find(|e| e.id == eid("text")).unwrap();
        let EntityDefinition::Defined { form, .. } = &row.definition else {
            panic!("a defined text")
        };
        match form.as_ref() {
            EntityForm::Text(text) => {
                assert!(charged(F3dLossCode::SketchTextStyleUnprojected));
                Some(text.text.content.as_str().to_owned())
            }
            _ => {
                assert!(charged(F3dLossCode::DesignSketchEntityNative));
                None
            }
        }
    };
    let own = text_parameter("content", held("8"));
    assert_eq!(
        read(std::slice::from_ref(&own), CONTENT_OWNER).as_deref(),
        Some("8")
    );
    assert_eq!(read(std::slice::from_ref(&own), CONTENT_OWNER + 1), None);
    assert_eq!(read(&[], CONTENT_OWNER), None);
    assert_eq!(
        read(&[text_parameter("content", held("9"))], CONTENT_OWNER),
        None
    );
    assert_eq!(
        read(&[text_parameter("content", number)], CONTENT_OWNER),
        None
    );
    let twin = text_parameter("twin", held("8"));
    assert_eq!(read(&[own, twin], CONTENT_OWNER), None);
}
