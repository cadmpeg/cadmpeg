// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::drawings::{Drawing, DrawingDefinition, Placed, Sheet, SheetSize, View};
use cadmpeg_ir::ids::Identity;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::pmi::{
    HorizontalAnchor, MeasuredAlong, MeasuredIn, Placement, PmiQuantity, PmiValue,
    PresentationForm, TextAnchor, VerticalAnchor,
};
use cadmpeg_ir::scalar::{Angle, PositiveLength, PositiveReal};
use cadmpeg_ir::units::FinitePoint3;
use cadmpeg_ir::units::{FiniteVector, NonzeroVector};
use cadmpeg_ir::Exactness;

use crate::chunks::{ArchiveVersion, TCODE_CRC};
use crate::loss::RhinoLossCode;
use crate::settings::{StandardUnit, UnitSystem};
use crate::test_support::test_archive::segment_curve_payload;
use crate::test_support::test_dump::{
    anonymous_chunk, crc_chunk, long_chunk, minimal_document, nested_crc_chunk, short_chunk, table,
    tagged_attributes, utf16_bytes,
};

const ARCHIVE: ArchiveVersion = ArchiveVersion::V6;
const PAGE: [u8; 16] = [0x21; 16];
const DETAIL: [u8; 16] = [0x22; 16];
const DIMENSION: [u8; 16] = [0x23; 16];
const DOT: [u8; 16] = [0x24; 16];
const ARROW: [u8; 16] = [0x26; 16];
const LINE_FAMILY: [f64; 4] = [30.0, 0.0, 15.0, 10.0];

fn doubles(values: &[f64]) -> Vec<u8> {
    values.iter().copied().flat_map(f64::to_le_bytes).collect()
}

#[derive(Clone, Copy)]
struct Camera {
    valid: i32,
    projection: i32,
    frustum: [f64; 6],
    view_scale: [f64; 3],
}

const TOP: Camera = Camera {
    valid: 1,
    projection: 1,
    frustum: [-1.0, 3.0, -1.0, 1.0, 0.1, 100.0],
    view_scale: [1.0, 1.0, 1.0],
};

fn viewport(id: [u8; 16], camera: Camera) -> Vec<u8> {
    let mut bytes = vec![0x15];
    for value in [camera.valid, camera.valid, 1, camera.projection] {
        bytes.extend(value.to_le_bytes());
    }
    for vector in [
        [10.0, 20.0, 30.0],
        [0.0, 0.0, -1.0],
        [-1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [-1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0],
    ] {
        bytes.extend(doubles(&vector));
    }
    bytes.extend(doubles(&camera.frustum));
    bytes.extend([0; 24]);
    bytes.extend(id);
    bytes.extend([0; 5]);
    bytes.extend(doubles(&[0.0; 3]));
    bytes.push(1);
    bytes.extend(doubles(&camera.view_scale));
    bytes
}

fn view_children(name: &str, viewport: &[u8], attributes: &[u8]) -> Vec<u8> {
    [
        crc_chunk(ARCHIVE, super::super::VIEW_VIEWPORT, viewport),
        crc_chunk(ARCHIVE, super::super::VIEW_NAME, &utf16_bytes(name)),
        crc_chunk(ARCHIVE, super::super::VIEW_ATTRIBUTES, attributes),
        short_chunk(ARCHIVE, super::super::TCODE_ENDOFTABLE, 0),
    ]
    .concat()
}

fn attributes(view_type: i32) -> Vec<u8> {
    let mut page = 7_i32.to_le_bytes().to_vec();
    page.extend(doubles(&[420.0, 297.0, 0.0, 0.0, 0.0, 0.0]));
    page.extend(utf16_bytes(""));
    let mut bytes = vec![0x12];
    bytes.extend(view_type.to_le_bytes());
    bytes.extend(doubles(&[100.0, 100.0]));
    bytes.extend([0; 16]);
    bytes.extend(doubles(&[0.0; 6]));
    bytes.extend([0; 16]);
    bytes.extend(anonymous_chunk(ARCHIVE, 0, &page));
    bytes
}

fn object(
    class: [u8; 16],
    payload: &[u8],
    id: [u8; 16],
    page: Option<[u8; 16]>,
    name: &str,
) -> Vec<u8> {
    let mut items = vec![(1, utf16_bytes(name)), (11, vec![1])];
    if let Some(page) = page {
        items.extend([(19, vec![2]), (20, page.to_vec())]);
    }
    let mut attributes = tagged_attributes(&items, 0);
    attributes[1..17].copy_from_slice(&id);

    let mut uuid = class.to_vec();
    uuid.extend(crc32fast::hash(&class).to_le_bytes());
    let class = [
        long_chunk(ARCHIVE, 0x0002_fffb, &uuid),
        crc_chunk(ARCHIVE, 0x0002_fffc, payload),
        short_chunk(ARCHIVE, 0x8002_7fff, 0),
    ]
    .concat();
    nested_crc_chunk(
        ARCHIVE,
        0x2000_8070 | TCODE_CRC,
        &[
            short_chunk(ARCHIVE, 0x8200_0071, 0x200),
            long_chunk(ARCHIVE, 0x0002_7ffa, &class),
            crc_chunk(ARCHIVE, 0x0200_8072, &attributes),
            short_chunk(ARCHIVE, 0x8200_007f, 0),
        ]
        .concat(),
    )
}

fn border() -> Vec<u8> {
    segment_curve_payload(3, &[20.0, 10.0, 0.0, 100.0, 50.0, 0.0])
}

fn detail(view: &[u8], ratio: Option<f64>, name: &str, page: Option<[u8; 16]>) -> Vec<u8> {
    let mut content = anonymous_chunk(ARCHIVE, 0, view);
    content.extend(anonymous_chunk(ARCHIVE, 0, &border()));
    content.extend(doubles(ratio.as_slice()));
    let payload = anonymous_chunk(ARCHIVE, i32::from(ratio.is_some()), &content);
    object(crate::detail::CLASS.to_wire(), &payload, DETAIL, page, name)
}

fn dimension(x_axis: [f64; 2], measured: [u8; 16], page: Option<[u8; 16]>) -> Vec<u8> {
    let [x, y] = x_axis;
    let plane = crate::dimensions::tests::plane_bytes(
        [50.0, 40.0, 0.0],
        [x, y, 0.0],
        [-y, x, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    );
    let mut payload = crate::dimensions::tests::dimension_payload(
        1,
        &doubles(&LINE_FAMILY),
        [0; 16],
        &plane,
        Some([5.0, 2.0]),
    );
    let unset = [[0; 16].as_slice(), &2.0_f64.to_le_bytes()].concat();
    let at = payload
        .windows(unset.len())
        .rposition(|window| window == unset)
        .expect("the detail reference");
    payload[at..at + 16].copy_from_slice(&measured);
    object(
        crate::dimensions::LINEAR.to_wire(),
        &payload,
        DIMENSION,
        page,
        "width",
    )
}

fn text(x_axis: [f64; 2]) -> Vec<u8> {
    aligned_text(x_axis, "T", [0, 1], true)
}

fn aligned_text(x_axis: [f64; 2], shown: &str, alignment: [i32; 2], wrapped: bool) -> Vec<u8> {
    let [x, y] = x_axis;
    let plane = crate::dimensions::tests::plane_bytes(
        [50.0, 40.0, 0.0],
        [x, y, 0.0],
        [-y, x, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    );
    let mut content = utf16_bytes(shown);
    content.extend(&plane);
    content.extend(doubles(&[1.0, 0.25]));
    content.extend(alignment.into_iter().flat_map(i32::to_le_bytes));
    content.extend(doubles(&[2.0]));
    content.push(u8::from(wrapped));
    let mut body = anonymous_chunk(ARCHIVE, 0, &content);
    body.extend([0; 16]);
    body.extend(&plane);
    body.extend(9_i32.to_le_bytes());
    body.extend(anonymous_chunk(ARCHIVE, 1, &[0]));
    body.extend(doubles(&[1.0, 0.0]));
    body.push(1);
    let payload = anonymous_chunk(ARCHIVE, 0, &anonymous_chunk(ARCHIVE, 4, &body));
    let class = crate::annotations::TEXT.to_wire();
    object(class, &payload, [0x25; 16], Some(PAGE), "")
}

fn dot() -> Vec<u8> {
    dot_of("A")
}

fn dot_of(text: &str) -> Vec<u8> {
    let mut payload = vec![0x11];
    payload.extend(doubles(&[12.0, 13.0, 0.0]));
    payload.extend(14_i32.to_le_bytes());
    payload.extend(utf16_bytes(text));
    payload.extend(utf16_bytes("Witness Sans"));
    payload.extend(0_i32.to_le_bytes());
    payload.extend(utf16_bytes("more"));
    object(
        crate::annotations::TEXT_DOT.to_wire(),
        &payload,
        DOT,
        Some(PAGE),
        "",
    )
}

fn arrow(tail: [f64; 3], head: [f64; 3], page: Option<[u8; 16]>) -> Vec<u8> {
    let mut payload = vec![0x10];
    payload.extend(doubles(&tail));
    payload.extend(doubles(&head));
    object(
        crate::annotations::V2_ANNOTATION_ARROW.to_wire(),
        &payload,
        ARROW,
        page,
        "north",
    )
}

fn decode(objects: &[Vec<u8>], page_unit: StandardUnit) -> DecodeResult {
    let mut views = 1_i32.to_le_bytes().to_vec();
    views.extend(nested_crc_chunk(
        ARCHIVE,
        super::super::VIEW_RECORD,
        &view_children("A3", &viewport(PAGE, TOP), &attributes(1)),
    ));
    let bytes = minimal_document(
        "60",
        &[
            table(ARCHIVE, 0x1000_0014, &[]),
            table(
                ARCHIVE,
                super::super::SETTINGS,
                &[crc_chunk(ARCHIVE, super::super::ACTIVE_VIEWS, &views)],
            ),
            table(ARCHIVE, 0x1000_0013, objects),
        ],
    );
    let mut scan = crate::container::scan_owned(bytes).expect("layout fixture");
    crate::test_support::test_dump::set_test_units(&mut scan, 1000.0);
    scan.metadata.settings.page_units = Some(UnitSystem::Standard(page_unit));
    crate::decode::decode_for_test(&scan)
}

fn drawing(result: &DecodeResult, number: usize) -> &Drawing {
    &result.ir().model.drawings[number]
}

fn view(result: &DecodeResult) -> (&Drawing, &View) {
    result
        .ir()
        .model
        .drawings
        .iter()
        .find_map(|drawing| match &drawing.definition {
            DrawingDefinition::View(view) => Some((drawing, view.as_ref())),
            _ => None,
        })
        .expect("a view")
}

fn sheet(result: &DecodeResult) -> (&Drawing, &Sheet) {
    result
        .ir()
        .model
        .drawings
        .iter()
        .find_map(|drawing| match &drawing.definition {
            DrawingDefinition::Sheet(sheet) => Some((drawing, sheet)),
            _ => None,
        })
        .expect("a sheet")
}

fn unstated(result: &DecodeResult) -> Vec<&str> {
    result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == RhinoLossCode::DrawingFactUnstated.kind())
        .filter_map(|loss| loss.message.split_once("does not state "))
        .map(|(_, what)| what)
        .collect()
}

fn derived(result: &DecodeResult, id: &str, field: &str) -> bool {
    result
        .source_fidelity()
        .annotations
        .exactness()
        .iter()
        .any(|(key, note)| {
            key.as_str() == id
                && note.fields().iter().any(|(name, exactness)| {
                    name.as_str() == field && *exactness == Exactness::Derived
                })
        })
}

fn near(left: Option<Point3>, right: [f64; 3]) -> bool {
    left.is_some_and(|left| left.distance(Point3::from(right)) < 1.0e-9)
}

fn top() -> Vec<u8> {
    view_children("Top", &viewport([0x31; 16], TOP), &attributes(2))
}

#[test]
fn a_page_is_a_sheet_that_lists_its_detail_views() {
    let result = decode(
        &[detail(&top(), Some(0.02), "left", Some(PAGE))],
        StandardUnit::Millimeters,
    );
    let (stated, listed) = sheet(&result);
    assert_eq!(stated.name.as_deref(), Some("A3"));
    assert_eq!(
        listed.size,
        PositiveLength::new(420.0)
            .zip(PositiveLength::new(297.0))
            .map(|(width, height)| SheetSize { width, height })
    );
    assert_eq!(
        stated.native_options.get("rhino:page_number"),
        Some(&crate::test_support::integer_option(7))
    );
    assert_eq!(
        stated.native_ref.as_ref().map(Identity::as_str),
        Some("rhino:document:view#active-0000")
    );
    let (drawn, stated) = view(&result);
    assert_eq!(
        listed.items,
        vec![Placed {
            drawing: drawn.id.clone(),
            position: FiniteVector::new([60.0, 30.0]),
            rotation: None,
        }]
    );
    assert_eq!(drawn.name.as_deref(), Some("left"));
    assert_eq!(drawn.visible, Some(true));
    assert_eq!(
        drawn.native_ref.as_ref().map(Identity::as_str),
        Some("rhino:document:view#detail-0000")
    );
    assert_eq!(
        drawn.native_options.get("rhino:view_name"),
        Some(&crate::test_support::text_option("Top"))
    );
    assert_eq!(stated.scale, PositiveReal::new(0.02));
    assert_eq!(stated.direction, NonzeroVector::new([0.0, 0.0, 1.0]));
    assert_eq!(stated.x_direction, NonzeroVector::new([0.0, 1.0, 0.0]));
    assert!(near(
        stated.origin.map(FinitePoint3::get),
        [10_000.0, 21_000.0, 30_000.0]
    ));
    assert_eq!(stated.perspective, None);
    assert!(unstated(&result).is_empty());
    assert!(result
        .ir()
        .geometry
        .curves
        .iter()
        .any(|curve| curve.id.as_str().ends_with(".detail-boundary")));
}

#[test]
fn a_scale_that_no_ratio_states_follows_from_the_border() {
    let result = decode(
        &[detail(&top(), None, "", Some(PAGE))],
        StandardUnit::Millimeters,
    );
    let (drawn, stated) = view(&result);
    assert_eq!(drawn.name.as_deref(), Some("Top"));
    assert_eq!(stated.scale, PositiveReal::new(0.02));
    assert!(derived(&result, drawn.id.as_str(), "definition.scale"));
    assert!(unstated(&result).is_empty());

    let wide = Camera {
        frustum: [-1.0, 4.0, -1.0, 1.0, 0.1, 100.0],
        ..TOP
    };
    let wide = view_children("Top", &viewport([0x31; 16], wide), &attributes(2));
    let result = decode(
        &[detail(&wide, None, "", Some(PAGE))],
        StandardUnit::Millimeters,
    );
    assert_eq!(view(&result).1.scale, None);
    assert_eq!(unstated(&result), ["its scale"]);
}

#[test]
fn a_perspective_detail_states_its_eye() {
    let camera = Camera {
        projection: 2,
        frustum: [-2.0, 2.0, -1.0, 1.0, 0.5, 100.0],
        ..TOP
    };
    let children = view_children("Eye", &viewport([0x31; 16], camera), &attributes(2));
    let result = decode(
        &[detail(&children, Some(1.0), "", Some(PAGE))],
        StandardUnit::Millimeters,
    );
    let (_, stated) = view(&result);
    assert_eq!(stated.perspective, PositiveLength::new(500.0));
    assert!(near(
        stated.origin.map(FinitePoint3::get),
        [10_000.0, 20_000.0, 29_500.0]
    ));
    assert_eq!(stated.scale, PositiveReal::new(0.02));

    let camera = Camera {
        frustum: [-1.0, 3.0, -1.0, 1.0, 0.5, 100.0],
        ..camera
    };
    let children = view_children("Eye", &viewport([0x31; 16], camera), &attributes(2));
    let result = decode(
        &[detail(&children, None, "", Some(PAGE))],
        StandardUnit::Millimeters,
    );
    assert_eq!(view(&result).1.perspective, None);
    assert_eq!(unstated(&result), ["the eye of its perspective"]);
}

#[test]
fn a_detail_states_no_fact_that_does_not_read() {
    let camera = Camera { valid: 0, ..TOP };
    let children = view_children("Top", &viewport([0x31; 16], camera), &attributes(2));
    let result = decode(
        &[detail(&children, Some(0.02), "", Some([0x99; 16]))],
        StandardUnit::Millimeters,
    );
    let (_, stated) = view(&result);
    assert_eq!(stated.origin, None);
    assert_eq!(stated.direction, None);
    assert_eq!(stated.scale, None);
    assert!(sheet(&result).1.items.is_empty());
    assert_eq!(unstated(&result), ["its camera", "its scale", "its page"]);

    let result = decode(
        &[detail(&[7, 8, 9], Some(0.02), "", Some(PAGE))],
        StandardUnit::Millimeters,
    );
    assert_eq!(drawing(&result, 0).native_ref, None);
    assert_eq!(unstated(&result), ["its camera", "its scale"]);
}

#[test]
fn a_page_dimension_measures_its_view_along_the_sheet() {
    let result = decode(
        &[
            dimension([0.0, 1.0], DETAIL, Some(PAGE)),
            detail(&top(), Some(0.02), "", Some(PAGE)),
        ],
        StandardUnit::Millimeters,
    );
    let (annotation, stated) = crate::test_support::dimension(result.ir());
    assert_eq!(annotation.name.as_deref(), Some("width"));
    assert_eq!(
        stated.measured,
        Some(MeasuredIn::View(view(&result).0.id.clone()))
    );
    assert_eq!(stated.along, Some(MeasuredAlong::SheetY));
    assert_eq!(stated.nominal, None);
    assert_eq!(
        annotation.native_options.get("rhino:distance_scale"),
        Some(&crate::test_support::real_option(2.0))
    );
    assert_eq!(unstated(&result), ["its measured value"]);

    let (shown, presentation) = crate::test_support::presentation(result.ir());
    assert_eq!(shown.visible, Some(true));
    assert_eq!(presentation.semantics, vec![annotation.id.clone()]);
    assert_eq!(
        presentation.placement,
        Some(Placement::Drawing {
            on: sheet(&result).0.id.clone(),
            at: FiniteVector::new([48.0, 45.0]),
            rotation: Angle::new(std::f64::consts::FRAC_PI_2),
        })
    );
    let Some(PresentationForm::Dimension(display)) = &presentation.form else {
        panic!("a dimension's display: {:?}", presentation.form);
    };
    assert_eq!(
        display.anchors,
        [[50.0, 40.0], [50.0, 70.0]].map(|point| FiniteVector::new(point).expect("finite"))
    );
    assert_eq!(display.line_at, FiniteVector::new([40.0, 55.0]));
}

#[test]
fn a_skew_page_dimension_measures_along_a_model_direction() {
    let result = decode(
        &[
            dimension([0.6, 0.8], DETAIL, Some(PAGE)),
            detail(&top(), Some(0.02), "", Some(PAGE)),
        ],
        StandardUnit::Meters,
    );
    let (annotation, stated) = crate::test_support::dimension(result.ir());
    assert_eq!(
        stated.along,
        NonzeroVector::new([-0.8, 0.6, 0.0]).map(MeasuredAlong::Direction)
    );
    assert_eq!(
        stated.literal_nominal(),
        PmiValue::new(60_000.0, PmiQuantity::Length)
    );
    assert!(derived(
        &result,
        annotation.id.as_str(),
        "definition.nominal"
    ));
}

#[test]
fn a_page_dimension_without_a_view_measures_its_sheet() {
    let result = decode(
        &[dimension([1.0, 0.0], [0; 16], Some(PAGE))],
        StandardUnit::Millimeters,
    );
    let (_, stated) = crate::test_support::dimension(result.ir());
    let on_sheet = Some(MeasuredIn::Sheet(sheet(&result).0.id.clone()));
    assert_eq!(stated.measured, on_sheet);
    assert_eq!(stated.along, Some(MeasuredAlong::SheetX));
    assert_eq!(unstated(&result), ["its measured value"]);

    let result = decode(
        &[dimension([0.6, 0.8], [0; 16], Some(PAGE))],
        StandardUnit::Meters,
    );
    let (_, stated) = crate::test_support::dimension(result.ir());
    assert_eq!(stated.measured, on_sheet);
    assert_eq!(stated.along, None);
    assert_eq!(unstated(&result), ["the direction it measures along"]);

    let result = decode(
        &[dimension([1.0, 0.0], [0x98; 16], Some(PAGE))],
        StandardUnit::Millimeters,
    );
    let (_, stated) = crate::test_support::dimension(result.ir());
    assert_eq!(stated.measured, None);
    assert!(unstated(&result).contains(&"the space it measures"));

    let result = decode(
        &[dimension([1.0, 0.0], [0; 16], Some([0x99; 16]))],
        StandardUnit::Millimeters,
    );
    let (_, presentation) = crate::test_support::presentation(result.ir());
    assert_eq!(presentation.placement, None);
    assert!(unstated(&result).contains(&"its placement"));
}

#[test]
fn a_text_on_a_page_is_turned_by_its_plane_and_its_rotation() {
    let result = decode(&[text([0.0, 1.0])], StandardUnit::Millimeters);
    let (_, presentation) = crate::test_support::presentation(result.ir());
    assert_eq!(
        presentation.placement,
        Some(Placement::Drawing {
            on: sheet(&result).0.id.clone(),
            at: FiniteVector::new([50.0, 40.0]),
            rotation: Angle::new(std::f64::consts::FRAC_PI_2 + 0.25),
        })
    );
}

#[test]
fn the_alignment_of_a_text_is_its_anchor() {
    use HorizontalAnchor::{Center, Left, Right};
    use VerticalAnchor::{Baseline, Bottom, Middle, Top};
    for (shown, alignment, wrapped, anchor) in [
        ("T", [0, 0], true, Some((Left, Top))),
        ("T", [1, 2], true, Some((Center, Baseline))),
        ("T", [2, 3], true, Some((Right, Middle))),
        ("T", [0, 6], true, Some((Left, Bottom))),
        ("T", [0, 5], false, Some((Left, Baseline))),
        ("T", [0, 5], true, None),
        ("T\nU", [0, 5], false, None),
        ("T", [0, 1], false, None),
        ("T", [0, 4], false, None),
        ("T", [3, 0], false, None),
    ] {
        let text = aligned_text([1.0, 0.0], shown, alignment, wrapped);
        let result = decode(&[text], StandardUnit::Millimeters);
        let (_, presentation) = crate::test_support::presentation(result.ir());
        let stated = presentation
            .anchor
            .map(|anchor| (anchor.horizontal, anchor.vertical));
        assert_eq!(stated, anchor, "{shown:?} {alignment:?} {wrapped}");
    }
}

#[test]
fn a_dot_has_no_markup() {
    let result = decode(
        &[dot_of("[[1/2]]\r\n{\\rtf1 x}")],
        StandardUnit::Millimeters,
    );
    let (_, presentation) = crate::test_support::presentation(result.ir());
    assert_eq!(presentation.text.as_deref(), Some("[[1/2]]\n{\\rtf1 x}"));
    assert_eq!(presentation.anchor, Some(TextAnchor::CENTER));
}

#[test]
fn a_dot_on_a_page_is_a_note_on_its_sheet() {
    let result = decode(&[dot()], StandardUnit::Millimeters);
    let (shown, presentation) = crate::test_support::presentation(result.ir());
    assert_eq!(presentation.form, Some(PresentationForm::Note));
    assert_eq!(presentation.text.as_deref(), Some("A"));
    assert_eq!(
        presentation.placement,
        Some(Placement::Drawing {
            on: sheet(&result).0.id.clone(),
            at: FiniteVector::new([12.0, 13.0]),
            rotation: None,
        })
    );
    assert_eq!(
        presentation
            .text_style
            .as_ref()
            .and_then(|style| style.font_family.as_deref()),
        Some("Witness Sans")
    );
    assert_eq!(
        shown.native_options.get("rhino:secondary_text"),
        Some(&crate::test_support::text_option("more"))
    );
    assert!(shown
        .native_ref
        .as_ref()
        .map(Identity::as_str)
        .is_some_and(|record| record.starts_with("rhino:document:text_dot#")));
}

#[test]
fn an_arrow_in_model_space_is_a_leader_that_draws_its_line() {
    let result = decode(
        &[arrow([1.0, 2.0, 3.0], [4.0, 6.0, 3.0], None)],
        StandardUnit::Millimeters,
    );
    let (shown, presentation) = crate::test_support::presentation(result.ir());
    assert_eq!(shown.name.as_deref(), Some("north"));
    assert_eq!(
        presentation.form,
        Some(PresentationForm::Leader { path: Vec::new() })
    );
    assert_eq!(
        presentation.placement,
        FinitePoint3::new(Point3::new(4000.0, 6000.0, 3000.0)).map(Placement::Point)
    );
    assert_eq!(presentation.text, None);
    let [stroke] = result.ir().geometry.curves.as_slice() else {
        panic!("one stroke");
    };
    assert_eq!(presentation.curves, std::slice::from_ref(&stroke.id));
    let Some(cadmpeg_ir::geometry::SolvedCurveGeometry::Nurbs(line)) = stroke.geometry.solved()
    else {
        panic!("a line of two poles");
    };
    assert_eq!(line.degree(), 1);
    assert_eq!(line.knots().as_slice(), [0.0, 0.0, 5000.0, 5000.0]);
    assert_eq!(
        line.control_points(),
        [
            Point3::new(1000.0, 2000.0, 3000.0),
            Point3::new(4000.0, 6000.0, 3000.0)
        ]
    );
    assert!(shown
        .native_ref
        .as_ref()
        .map(Identity::as_str)
        .is_some_and(|record| record.starts_with("rhino:document:annotation_arrow#")));
    assert!(unstated(&result).is_empty());
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == RhinoLossCode::ObjectFamilyNotTransferred.kind()));
    assert!(cadmpeg_check::validate::validate_neutral(result.ir())
        .expect("validate the neutral model")
        .is_ok());
}

#[test]
fn an_arrow_on_a_page_is_a_leader_from_its_head_on_its_sheet() {
    let result = decode(
        &[arrow([1.0, 2.0, 0.0], [4.0, 6.0, 0.0], Some(PAGE))],
        StandardUnit::Millimeters,
    );
    let (_, presentation) = crate::test_support::presentation(result.ir());
    assert_eq!(
        presentation.form,
        Some(PresentationForm::Leader {
            path: [[4.0, 6.0], [1.0, 2.0]]
                .map(|point| FiniteVector::new(point).expect("finite"))
                .to_vec()
        })
    );
    assert_eq!(
        presentation.placement,
        Some(Placement::Drawing {
            on: sheet(&result).0.id.clone(),
            at: FiniteVector::new([4.0, 6.0]),
            rotation: None,
        })
    );
    assert!(presentation.curves.is_empty());
    assert!(result.ir().geometry.curves.is_empty());
}

#[test]
fn an_arrow_of_one_point_or_of_an_unknown_page_draws_nothing() {
    for (head, page, missing) in [
        ([1.0, 2.0, 3.0], None, "its direction"),
        ([4.0, 6.0, 3.0], Some([0x7f; 16]), "its placement"),
    ] {
        let result = decode(
            &[arrow([1.0, 2.0, 3.0], head, page)],
            StandardUnit::Millimeters,
        );
        let (_, presentation) = crate::test_support::presentation(result.ir());
        assert_eq!(
            presentation.form,
            Some(PresentationForm::Leader { path: Vec::new() })
        );
        assert!(presentation.curves.is_empty());
        assert!(result.ir().geometry.curves.is_empty());
        assert_eq!(unstated(&result), [missing]);
    }
}
