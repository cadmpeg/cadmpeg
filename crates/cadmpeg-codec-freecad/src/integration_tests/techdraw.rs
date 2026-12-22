// SPDX-License-Identifier: Apache-2.0

use super::decode;
use crate::test_support::test_archive::assert_valid_document;
use crate::test_support::{dimension, presentation, value_and_anchors};
use cadmpeg_ir::drawings::{Drawing, DrawingDefinition, Placed, Sheet, Template, View};
use cadmpeg_ir::pmi::{
    AngleSelection, MeasuredAlong, MeasuredIn, Placement, PmiDimensionKind, PmiTarget,
    PresentationForm, ViewElementRef,
};

const EPS_ANGLE_DEGREES: f64 = 1.0e-12;
const EPS_SCALE: f64 = 1.0e-9;

const BOX_VOLUME_TOLERANCE: f64 = 1.0e-5;
const BOX_AREA_TOLERANCE: f64 = 1.0e-5;
const BOX_BOUNDS_TOLERANCE: f64 = 1.0e-6;
const SHAPE_VOLUME_TOLERANCE: f64 = 1.0e-5;
const SHAPE_AREA_TOLERANCE: f64 = 1.0e-5;
const SHAPE_BOUNDS_TOLERANCE: f64 = 1.0e-6;
const WIRE_LENGTH_TOLERANCE: f64 = 1.0e-6;

fn assert_authored_box_measures(ir: &cadmpeg_ir::document::CadIr, label: &str) {
    let state = crate::test_support::state_of(ir, "Box", false).expect("Box state");
    let [body] = state.geometry.bodies.as_slice() else {
        panic!("Box must produce one body")
    };
    let body_id = &body.id;
    let report = cadmpeg_measure::test_support::round_trip::measured(label, ir).unwrap();
    let body = report
        .bodies()
        .iter()
        .find(|body| body.body() == body_id.as_str())
        .unwrap();
    let volume = body
        .volume()
        .as_ref()
        .unwrap()
        .measured()
        .unwrap()
        .value()
        .value
        .get();
    assert!(
        (volume - 6000.0).abs() < BOX_VOLUME_TOLERANCE,
        "{label}: {volume}"
    );
    let area = body
        .area()
        .as_ref()
        .unwrap()
        .measured()
        .unwrap()
        .value()
        .value
        .get();
    assert!(
        (area - 2200.0).abs() < BOX_AREA_TOLERANCE,
        "{label}: {area}"
    );
    let bounds = body.bbox().measured().unwrap().value();
    for (actual, expected) in bounds
        .min
        .coordinates()
        .into_iter()
        .chain(bounds.max.coordinates())
        .zip([0.0, 0.0, 0.0, 30.0, 20.0, 10.0])
    {
        assert!(
            (actual.get() - expected).abs() < BOX_BOUNDS_TOLERANCE,
            "{label}: bound {} expected {expected}",
            actual.get()
        );
    }
}

fn assert_authored_triangle_measure(
    ir: &cadmpeg_ir::document::CadIr,
    report: &cadmpeg_measure::report::MeasureReport,
    label: &str,
) {
    let state = crate::test_support::state_of(ir, "Triangle", false).expect("Triangle state");
    let [body] = state.geometry.bodies.as_slice() else {
        panic!("Triangle must produce one body")
    };
    let body_id = &body.id;
    let triangle = report
        .bodies()
        .iter()
        .find(|body| body.body() == body_id.as_str())
        .unwrap_or_else(|| panic!("{label}: no measured body for Triangle output"));
    let length = triangle
        .length()
        .as_ref()
        .unwrap()
        .measured()
        .unwrap()
        .value()
        .value
        .get();
    let expected_length = 50.0 + 1700.0_f64.sqrt();
    assert!(
        (length - expected_length).abs() < WIRE_LENGTH_TOLERANCE,
        "{label} Triangle: length {length}, expected {expected_length}"
    );
    let bounds = triangle.bbox().measured().unwrap().value();
    for (actual, expected) in bounds
        .min
        .coordinates()
        .into_iter()
        .chain(bounds.max.coordinates())
        .zip([10.0, 20.0, 0.0, 50.0, 30.0, 0.0])
    {
        assert!(
            (actual.get() - expected).abs() < SHAPE_BOUNDS_TOLERANCE,
            "{label} Triangle: bound {}, expected {expected}",
            actual.get()
        );
    }
}

fn assert_authored_fixture_shape_measures(
    ir: &cadmpeg_ir::document::CadIr,
    label: &str,
    box_length: f64,
    cylinder_radius: f64,
) {
    let report = cadmpeg_measure::test_support::round_trip::measured(label, ir).unwrap();
    let body_for_feature = |name: &str| {
        let state = crate::test_support::state_of(ir, name, false).expect("feature state");
        let [body] = state.geometry.bodies.as_slice() else {
            panic!("{name} must produce one body")
        };
        let body_id = &body.id;
        report
            .bodies()
            .iter()
            .find(|body| body.body() == body_id.as_str())
            .unwrap_or_else(|| panic!("{label}: no measured body for {name} output"))
    };

    let box_body = body_for_feature("Box");
    let cylinder_body = body_for_feature("Cylinder");
    for (name, body, expected_volume, expected_area, expected_bounds) in [
        (
            "Box",
            box_body,
            box_length * 20.0 * 10.0,
            2.0 * (box_length * 20.0 + box_length * 10.0 + 20.0 * 10.0),
            [0.0, 0.0, 0.0, box_length, 20.0, 10.0],
        ),
        (
            "Cylinder",
            cylinder_body,
            std::f64::consts::PI * cylinder_radius.powi(2) * 10.0,
            2.0 * std::f64::consts::PI * cylinder_radius * (cylinder_radius + 10.0),
            [
                -cylinder_radius,
                -cylinder_radius,
                0.0,
                cylinder_radius,
                cylinder_radius,
                10.0,
            ],
        ),
    ] {
        let volume = body
            .volume()
            .as_ref()
            .unwrap()
            .measured()
            .unwrap()
            .value()
            .value
            .get();
        assert!(
            (volume - expected_volume).abs() < SHAPE_VOLUME_TOLERANCE,
            "{label} {name}: volume {volume}, expected {expected_volume}"
        );
        let area = body
            .area()
            .as_ref()
            .unwrap()
            .measured()
            .unwrap()
            .value()
            .value
            .get();
        assert!(
            (area - expected_area).abs() < SHAPE_AREA_TOLERANCE,
            "{label} {name}: area {area}, expected {expected_area}"
        );
        let bounds = body.bbox().measured().unwrap().value();
        for (actual, expected) in bounds
            .min
            .coordinates()
            .into_iter()
            .chain(bounds.max.coordinates())
            .zip(expected_bounds)
        {
            assert!(
                (actual.get() - expected).abs() < SHAPE_BOUNDS_TOLERANCE,
                "{label} {name}: bound {}, expected {expected}",
                actual.get()
            );
        }
    }

    assert_authored_triangle_measure(ir, &report, label);
}

fn drawing<'a>(ir: &'a cadmpeg_ir::CadIr, name: &str) -> &'a Drawing {
    ir.model
        .drawings
        .iter()
        .find(|drawing| drawing.id.as_str().ends_with(&format!("#{name}:entity")))
        .unwrap_or_else(|| panic!("{name}"))
}

fn view<'a>(ir: &'a cadmpeg_ir::CadIr, name: &str) -> &'a View {
    match &drawing(ir, name).definition {
        DrawingDefinition::View(view) => view,
        other => panic!("{name} is {other:?}"),
    }
}

fn sheet<'a>(ir: &'a cadmpeg_ir::CadIr, name: &str) -> &'a Sheet {
    match &drawing(ir, name).definition {
        DrawingDefinition::Sheet(sheet) => sheet,
        other => panic!("{name} is {other:?}"),
    }
}

fn template<'a>(ir: &'a cadmpeg_ir::CadIr, name: &str) -> &'a Template {
    match &drawing(ir, name).definition {
        DrawingDefinition::Template(template) => template,
        other => panic!("{name} is {other:?}"),
    }
}

/// The one listing of `name` among the records that list views.
fn placed<'a>(ir: &'a cadmpeg_ir::CadIr, name: &str) -> &'a Placed {
    let id = &drawing(ir, name).id;
    let listings = ir
        .model
        .drawings
        .iter()
        .flat_map(|drawing| match &drawing.definition {
            DrawingDefinition::Sheet(sheet) => sheet.items.as_slice(),
            DrawingDefinition::ProjectionGroup(group) => group.items.as_slice(),
            DrawingDefinition::Clip(clip) => clip.items.as_slice(),
            _ => &[],
        })
        .filter(|placed| &placed.drawing == id)
        .collect::<Vec<_>>();
    let [placed] = listings.as_slice() else {
        panic!("{name} is listed {} times", listings.len())
    };
    placed
}

/// The names of what a record shows: the feature, or the stored object.
fn shown(ir: &cadmpeg_ir::CadIr, name: &str) -> Vec<String> {
    drawing(ir, name)
        .shows()
        .iter()
        .map(|shown| match &shown.entity {
            cadmpeg_ir::pmi::PmiTarget::Feature { feature } => ir
                .design
                .features
                .iter()
                .find(|record| &record.id == feature)
                .and_then(|record| record.name.clone())
                .unwrap(),
            other => panic!("{name} shows {other:?}"),
        })
        .collect()
}

fn assert_authored_view(
    ir: &cadmpeg_ir::document::CadIr,
    name: &str,
    source: &str,
    position: [f64; 2],
    scale: f64,
    direction: [f64; 3],
    rotation_degrees: f64,
) {
    let placed = placed(ir, name);
    let stated = view(ir, name);
    assert_eq!(placed.position.unwrap().get(), position, "{name}");
    assert!(
        (placed.rotation.unwrap().get().to_degrees() - rotation_degrees).abs() < EPS_ANGLE_DEGREES,
        "{name}"
    );
    assert_eq!(stated.scale.unwrap().get(), scale, "{name}");
    assert_eq!(stated.direction.unwrap().as_raw(), &direction, "{name}");
    assert_eq!(
        stated.x_direction.unwrap().as_raw(),
        &[1.0, 0.0, 0.0],
        "{name}"
    );
    assert_eq!(shown(ir, name), [source], "{name} source");
}

/// A kind that a dimension states, with the sheet axis it measures along.
type Kind = (PmiDimensionKind, Option<MeasuredAlong>);

const DISTANCE: Kind = (PmiDimensionKind::Linear, None);
const HORIZONTAL: Kind = (PmiDimensionKind::Linear, Some(MeasuredAlong::SheetX));
const VERTICAL: Kind = (PmiDimensionKind::Linear, Some(MeasuredAlong::SheetY));
const RADIUS: Kind = (PmiDimensionKind::Radius, None);
const DIAMETER: Kind = (PmiDimensionKind::Diameter, None);
const ANGLE: Kind = (PmiDimensionKind::Angular, None);

fn assert_kind(ir: &cadmpeg_ir::CadIr, name: &str, kind: &Kind) {
    let (_, dimension) = dimension(ir, name);
    assert_eq!(&dimension.dimension, &kind.0, "{name}");
    assert_eq!(&dimension.along, &kind.1, "{name}");
    assert!(
        matches!(dimension.measured, Some(MeasuredIn::View(_))),
        "{name}"
    );
}

/// The stored label position is the display's, and the anchors are in the
/// frame of the view, before its scale, rotation, and place on the page.
fn assert_authored_dimension(
    ir: &cadmpeg_ir::document::CadIr,
    name: &str,
    position: [f64; 2],
    expected_references: &[(&str, &[&str])],
    expected_anchors: &[[f64; 2]],
) {
    assert!(
        !ir.model
            .drawings
            .iter()
            .any(|drawing| drawing.id.as_str().ends_with(&format!("#{name}:entity"))),
        "{name} is an annotation and no drawing"
    );
    let (semantic, _) = dimension(ir, name);
    let (_, shown) = presentation(ir, name);
    assert_eq!(shown.semantics, vec![semantic.id.clone()], "{name}");
    let host = drawing(ir, expected_references[0].0);
    assert_eq!(
        shown.placement,
        Some(Placement::Drawing {
            on: host.id.clone(),
            at: cadmpeg_ir::units::FiniteVector::new(position),
            rotation: None,
        }),
        "{name}"
    );
    let targets = semantic
        .targets
        .iter()
        .map(|target| match &target.entity {
            PmiTarget::ViewElement {
                view,
                element: Some(ViewElementRef::Native(name)),
            } => match &name.value {
                cadmpeg_ir::design::names::NativeNameValue::Text(text) => {
                    (view.clone(), text.as_str().to_owned())
                }
                other => panic!("{other:?}"),
            },
            other => panic!("{name} measures {other:?}"),
        })
        .collect::<Vec<_>>();
    let expected = expected_references
        .iter()
        .flat_map(|(view, elements)| {
            elements
                .iter()
                .map(|element| (drawing(ir, view).id.clone(), (*element).to_owned()))
        })
        .collect::<Vec<_>>();
    assert_eq!(targets, expected, "{name} references");
    assert_eq!(
        value_and_anchors(ir, name).1.as_slice(),
        expected_anchors,
        "{name} anchors"
    );
}

fn assert_note(ir: &cadmpeg_ir::CadIr, name: &str, text: &str) {
    let (_, note) = presentation(ir, name);
    assert_eq!(note.form, Some(PresentationForm::Note), "{name}");
    assert_eq!(note.text.as_deref(), Some(text), "{name}");
    assert!(
        matches!(
            &note.placement,
            Some(Placement::Drawing { at: Some(_), .. })
        ),
        "{name}"
    );
}

#[test]
fn physical_page_template_and_saved_dimension_are_exact() {
    let result =
        decode(include_bytes!("../../../../corpus/freecad_fcstd/fixtures/techdraw.FCStd").to_vec());
    let ir = result.ir();
    assert_valid_document(ir);
    let page = sheet(ir, "Page");
    let used = page.template.as_ref().unwrap();
    assert_eq!(*used, drawing(ir, "Template").id);
    let template = template(ir, "Template");
    let size = template.size.as_ref().unwrap();
    assert_eq!((size.width.get(), size.height.get()), (210.0, 297.0));
    let geometry = template.geometry.as_ref().unwrap();
    assert_eq!(geometry.curves.len(), 6);
    assert_eq!(geometry.texts[0].text, "Synthetic box");
    assert_eq!(geometry.texts[0].position, [115.0, 19.0]);
    assert_eq!(geometry.texts[0].height.unwrap().get(), 4.0);
    assert_kind(ir, "Length", &HORIZONTAL);
    assert_eq!(value_and_anchors(ir, "Length").0, Some(30.0));
    assert_authored_dimension(
        ir,
        "Length",
        [65.0, 160.0],
        &[("Front", &["Edge3"])],
        &[[-15.0, 5.0], [15.0, 5.0]],
    );
    assert_eq!(
        page.items
            .iter()
            .map(|placed| &placed.drawing)
            .collect::<Vec<_>>(),
        ["Front", "Top"].map(|name| &drawing(ir, name).id)
    );
    assert_eq!(drawing(ir, "Page").unstated, None);
    for (name, position, scale, direction) in [
        ("Front", [65.0, 180.0], 2.0, [0.0, -1.0, 0.0]),
        ("Top", [65.0, 230.0], 1.0, [0.0, 0.0, 1.0]),
    ] {
        assert_eq!(placed(ir, name).position.unwrap().get(), position);
        assert_eq!(view(ir, name).scale.unwrap().get(), scale);
        assert_eq!(view(ir, name).direction.unwrap().as_raw(), &direction);
        assert_eq!(shown(ir, name), ["Box"]);
    }
    assert_note(ir, "Note", "Synthetic box\n30 x 20 x 10 mm");
    assert_authored_box_measures(ir, "techdraw");
    assert_eq!(
        result
            .report()
            .losses
            .iter()
            .filter(|loss| loss
                .message
                .contains("projected edges are not stored curves"))
            .count(),
        2
    );
}

#[test]
fn a_page_written_to_step_reads_back() {
    use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeInput, Encoder};
    use cadmpeg_ir::codec::{Codec, DecodeOptions};

    let source =
        decode(include_bytes!("../../../../corpus/freecad_fcstd/fixtures/techdraw.FCStd").to_vec());
    let codec = cadmpeg_codec_step::StepCodec::default();
    let target = TargetRequest::Explicit("ap242e3");
    let plan = codec
        .plan(EncodeInput::new(source.ir(), None).with_target(target))
        .unwrap();
    let mut step = Vec::new();
    plan.write_to(&mut step).unwrap();
    let result = codec
        .decode(&mut std::io::Cursor::new(step), &DecodeOptions::default())
        .unwrap();
    let ir = result.ir();
    assert_valid_document(ir);
    let labelled = |label: &str| {
        let mut drawings = ir.model.drawings.iter();
        drawings
            .find(|drawing| drawing.name.as_deref() == Some(label))
            .unwrap_or_else(|| panic!("{label}: {:#?}", ir.model.drawings))
    };
    let of_source = |name: &str| labelled(drawing(source.ir(), name).name.as_deref().unwrap());
    let page = of_source("Page");
    let DrawingDefinition::Sheet(sheet) = &page.definition else {
        panic!("{page:?}")
    };
    let size = sheet.size.unwrap();
    assert_eq!((size.width.get(), size.height.get()), (210.0, 297.0));
    for (name, position, scale, direction) in [
        ("Front", [65.0, 180.0], 2.0, [0.0, -1.0, 0.0]),
        ("Top", [65.0, 230.0], 1.0, [0.0, 0.0, 1.0]),
    ] {
        let drawing = of_source(name);
        let mut items = sheet.items.iter();
        let placed = items.find(|placed| placed.drawing == drawing.id).unwrap();
        assert_eq!(placed.position.unwrap().get(), position);
        let DrawingDefinition::View(view) = &drawing.definition else {
            panic!("{drawing:?}")
        };
        assert!((view.scale.unwrap().get() - scale).abs() < EPS_SCALE);
        assert_eq!(view.direction.unwrap().as_raw(), &direction);
        assert_eq!(view.shows.len(), 1);
        // The file states no model point at the origin.
        assert_eq!(view.origin, None);
    }
    let text = presentation(source.ir(), "Note").1.text.clone();
    let mut notes = ir.model.pmi.iter().filter_map(|annotation| {
        let cadmpeg_ir::pmi::PmiDefinition::Presentation(note) = &annotation.definition else {
            return None;
        };
        (note.text == text).then_some(note)
    });
    let note = notes.next().unwrap();
    let Some(Placement::Drawing {
        on, at: Some(at), ..
    }) = &note.placement
    else {
        panic!("{note:?}")
    };
    assert_eq!(*on, page.id);
    assert_eq!(at.as_raw(), &[120.0, 100.0]);
    assert!(note.anchor.is_some());
}

#[test]
fn authored_techdraw_views_keep_page_ownership_and_saved_parameters() {
    let result = decode(
        include_bytes!("../../../../corpus/freecad_fcstd/fixtures/techdraw-views.FCStd").to_vec(),
    );
    let ir = result.ir();
    assert_valid_document(ir);
    let page = sheet(ir, "Page");
    for name in ["Front", "Top", "Section", "Detail", "TriangleView"] {
        assert!(
            page.items
                .iter()
                .any(|placed| placed.drawing == drawing(ir, name).id),
            "{name} is placed on the page"
        );
    }
    assert_note(ir, "Note", "Synthetic box\n30 x 20 x 10 mm");

    assert_authored_view(
        ir,
        "TriangleView",
        "Triangle",
        [105.0, 148.5],
        2.0,
        [0.0, 0.0, 1.0],
        30.0,
    );
    for (name, kind, value) in [("Euclidean", DISTANCE, 30.0), ("Vertical", VERTICAL, 10.0)] {
        assert_kind(ir, name, &kind);
        assert_eq!(value_and_anchors(ir, name).0, Some(value), "{name}");
    }

    assert_eq!(shown(ir, "Projection"), ["Box"]);
    for (name, position, scale, direction) in [
        ("Front", [65.0, 180.0], 2.0, [0.0, -1.0, 0.0]),
        ("Top", [65.0, 230.0], 1.0, [0.0, 0.0, 1.0]),
    ] {
        assert_eq!(placed(ir, name).position.unwrap().get(), position);
        assert_eq!(view(ir, name).scale.unwrap().get(), scale);
        assert_eq!(view(ir, name).direction.unwrap().as_raw(), &direction);
        assert_eq!(shown(ir, name), ["Box"]);
    }

    let front = &drawing(ir, "Front").id;
    assert_eq!(shown(ir, "Section"), ["Box"]);
    for name in ["Section", "Detail"] {
        assert_eq!(drawing(ir, name).derivation_of(), Some(front), "{name}");
    }
    let Some(cadmpeg_ir::drawings::ViewDerivation::Section { normal, .. }) =
        &view(ir, "Section").derivation
    else {
        panic!("section")
    };
    assert_eq!(normal.unwrap().as_raw(), &[1.0, 0.0, 0.0]);
    let properties = ir
        .native
        .namespace_any("fcstd")
        .unwrap()
        .arena_as::<crate::native::PropertyRecord>("properties")
        .unwrap();
    let section_normal = properties
        .iter()
        .find(|property| {
            property.owner == crate::native::native_id("object", "Section")
                && property.name == "SectionNormal"
        })
        .unwrap();
    assert_eq!(section_normal.type_name, "App::PropertyVector");
    assert_eq!(section_normal.values().len(), 1);
    assert_eq!(
        ["valueX", "valueY", "valueZ"].map(|axis| {
            section_normal.values()[0].attributes[axis]
                .parse::<f64>()
                .unwrap()
        }),
        [1.0, 0.0, 0.0]
    );
    assert_authored_box_measures(ir, "techdraw-views");
    let report = cadmpeg_measure::test_support::round_trip::measured("techdraw-views", ir).unwrap();
    assert_authored_triangle_measure(ir, &report, "techdraw-views");
}

#[test]
fn drawing_only_pages_keep_independent_physical_sheets() {
    let result = decode(
        include_bytes!("../../../../corpus/freecad_fcstd/fixtures/techdraw-pages.FCStd").to_vec(),
    );
    assert_valid_document(result.ir());
    let ir = result.ir();
    let pages = ir
        .model
        .drawings
        .iter()
        .filter(|drawing| matches!(drawing.definition, DrawingDefinition::Sheet(_)))
        .count();
    assert_eq!(pages, 2);
    assert_ne!(
        drawing(ir, "FirstTemplate").id,
        drawing(ir, "SecondTemplate").id
    );
    for (name, template_name) in [("First", "FirstTemplate"), ("Second", "SecondTemplate")] {
        let page = sheet(ir, name);
        assert_eq!(
            page.template.as_ref(),
            Some(&drawing(ir, template_name).id),
            "{name} template"
        );
        let template = template(ir, template_name);
        let size = template.size.as_ref().unwrap();
        assert_eq!((size.width.get(), size.height.get()), (210.0, 297.0));
        let geometry = template.geometry.as_ref().unwrap();
        assert_eq!(geometry.texts.len(), 1, "{name} template title");
        assert_eq!(
            geometry.texts[0].text, "Synthetic box",
            "{name} template title"
        );
        assert_eq!(
            geometry.texts[0].position,
            [115.0, 19.0],
            "{name} template title"
        );
        assert_eq!(
            geometry.texts[0].height.unwrap().get(),
            4.0,
            "{name} template title"
        );
        let note_name = format!("{name}Note");
        assert_note(ir, &note_name, name);
        let (_, note) = presentation(ir, &note_name);
        let style = note.text_style.as_ref().unwrap();
        assert_eq!(style.height.unwrap().get(), 5.0);
        assert!(page.items.is_empty(), "{name} lists its note only");
        assert_eq!(drawing(ir, name).unstated, None);
    }
}

#[test]
fn expanded_templates_dimensions_and_view_families_keep_exact_data_and_losses() {
    use cadmpeg_ir::drawings::DrawingCurveGeometry;
    let result = decode(
        include_bytes!("../../../../corpus/freecad_fcstd/fixtures/techdraw-dimensions.FCStd")
            .to_vec(),
    );
    assert_valid_document(result.ir());
    assert_authored_fixture_shape_measures(result.ir(), "techdraw-dimensions", 30.0, 7.0);
    let model = &result.ir().model;
    for (name, kind, value, anchor_count) in [
        ("Length", HORIZONTAL, 30.0, 2),
        ("Euclidean", DISTANCE, 30.0, 2),
        ("Vertical", VERTICAL, 10.0, 2),
        ("Radius", RADIUS, 7.0, 2),
        ("Diameter", DIAMETER, 14.0, 2),
        ("Angle", ANGLE, std::f64::consts::FRAC_PI_2, 0),
    ] {
        assert_kind(result.ir(), name, &kind);
        let (stated, anchors) = value_and_anchors(result.ir(), name);
        assert_eq!(stated, Some(value), "{name}");
        assert_eq!(anchors.len(), anchor_count, "{name}");
    }
    for (name, source, position, scale, direction, rotation) in [
        ("Front", "Box", [65.0, 180.0], 2.0, [0.0, -1.0, 0.0], 0.0),
        (
            "TriangleView",
            "Triangle",
            [105.0, 148.5],
            2.0,
            [0.0, 0.0, 1.0],
            30.0,
        ),
        (
            "Circular",
            "Cylinder",
            [105.0, 148.5],
            1.0,
            [0.0, 0.0, 1.0],
            0.0,
        ),
    ] {
        assert_authored_view(
            result.ir(),
            name,
            source,
            position,
            scale,
            direction,
            rotation,
        );
    }
    for (name, position, references, anchors) in [
        (
            "Length",
            [65.0, 160.0],
            &[("Front", &["Edge3"][..])][..],
            &[[-15.0, 5.0], [15.0, 5.0]][..],
        ),
        (
            "Euclidean",
            [90.0, 160.0],
            &[("Front", &["Edge3"][..])][..],
            &[[-15.0, 5.0], [15.0, 5.0]][..],
        ),
        (
            "Vertical",
            [90.0, 160.0],
            &[("Front", &["Edge1"][..])][..],
            &[[15.0, -5.0], [15.0, 5.0]][..],
        ),
        (
            "Radius",
            [140.0, 200.0],
            &[("Circular", &["Edge0"][..])][..],
            &[[0.0, 0.0], [7.0, 0.0]][..],
        ),
        (
            "Diameter",
            [140.0, 200.0],
            &[("Circular", &["Edge0"][..])][..],
            &[[-7.0, 0.0], [7.0, 0.0]][..],
        ),
        (
            "Angle",
            [140.0, 200.0],
            &[("Front", &["Edge1"][..]), ("Front", &["Edge3"][..])][..],
            &[][..],
        ),
    ] {
        assert_authored_dimension(result.ir(), name, position, references, anchors);
    }
    let template = model
        .drawings
        .iter()
        .find_map(|drawing| match &drawing.definition {
            DrawingDefinition::Template(template) => template.geometry.as_ref(),
            _ => None,
        })
        .unwrap();
    assert_eq!(template.texts[0].text, "Edited title");
    assert_eq!(template.curves.len(), 8);
    assert!(
        matches!(&template.curves[6],DrawingCurveGeometry::Circle { center, radius } if *center == [50.0,247.0] && radius.get() == 10.0)
    );
    assert!(
        matches!(&template.curves[7],DrawingCurveGeometry::Arc { center, start, end, .. } if *center == [20.0,267.0] && *start == [20.0,277.0] && *end == [30.0,267.0])
    );
    let views = model
        .drawings
        .iter()
        .filter(|drawing| matches!(drawing.definition, DrawingDefinition::View(_)))
        .collect::<Vec<_>>();
    assert!(!views.is_empty());
    for view in views {
        let object = view.native_ref.as_ref().unwrap();
        assert!(
            result
                .report()
                .losses
                .iter()
                .any(|loss| loss.message.contains(object.as_str())
                    && loss
                        .message
                        .contains("projected edges are not stored curves")),
            "{object}"
        );
    }
    assert!(model
        .drawings
        .iter()
        .any(|drawing| matches!(drawing.definition, DrawingDefinition::ProjectionGroup(_))));
}

#[test]
fn a_dimension_of_a_clipped_view_keeps_its_measurement_and_anchors() {
    use crate::test_support::test_archive::rewrite_entry;
    let fixture = include_bytes!("../../../../corpus/freecad_fcstd/fixtures/techdraw.FCStd");
    let baseline = decode(fixture.to_vec());
    let bytes = rewrite_entry(fixture, "Document.xml", |bytes| {
        let source = std::str::from_utf8(bytes).unwrap();
        let declaration = "type=\"TechDraw::DrawViewPart\" name=\"Top\"";
        assert_eq!(source.matches(declaration).count(), 1);
        let source = source.replace(declaration, "type=\"TechDraw::DrawViewClip\" name=\"Top\"");
        let start = source
            .find("<Object name=\"Top\" Extensions=\"True\">")
            .unwrap();
        let property_start = start
            + source[start..]
                .find("<Properties Count=\"31\" TransientCount=\"0\">")
                .unwrap();
        let open = "<Properties Count=\"31\" TransientCount=\"0\">";
        let replacement = "<Properties Count=\"32\" TransientCount=\"0\"><Property name=\"Views\" type=\"App::PropertyLinkList\"><LinkList count=\"1\"><Link value=\"Front\"/></LinkList></Property>";
        let mut output = source;
        output.replace_range(property_start..property_start + open.len(), replacement);
        output.into_bytes()
    });
    let relative = decode(bytes);
    assert_valid_document(relative.ir());
    let stated = value_and_anchors(relative.ir(), "Length");
    assert_eq!(stated, value_and_anchors(baseline.ir(), "Length"));
    assert_eq!(stated, (Some(30.0), vec![[-15.0, 5.0], [15.0, 5.0]]));
    let front = placed(relative.ir(), "Front");
    assert_eq!(front.position.unwrap().get(), [65.0, 180.0]);
    let front = drawing(relative.ir(), "Front");
    assert!(front
        .native_options
        .keys()
        .all(|key| { !["fcstd:X", "fcstd:Y"].contains(&key.as_str()) }));
}

#[test]
fn a_rotated_view_gives_no_axis_distance_but_its_anchors() {
    use crate::test_support::test_archive::rewrite_entry;
    let fixture = include_bytes!("../../../../corpus/freecad_fcstd/fixtures/techdraw.FCStd");
    let bytes = rewrite_entry(fixture, "Document.xml", |bytes| {
        let source = std::str::from_utf8(bytes).unwrap();
        let flat = "<Float value=\"0.0000000000000000\"/>";
        assert!(source.contains(flat));
        source
            .replace(flat, "<Float value=\"30.0000000000000000\"/>")
            .into_bytes()
    });
    let result = decode(bytes);
    assert_valid_document(result.ir());
    assert_eq!(
        value_and_anchors(result.ir(), "Length"),
        (None, vec![[-15.0, 5.0], [15.0, 5.0]])
    );
}

#[test]
fn display_flags_do_not_refuse_a_measurement() {
    use crate::test_support::test_archive::rewrite_entry;
    let fixture = include_bytes!("../../../../corpus/freecad_fcstd/fixtures/techdraw.FCStd");
    let bytes = rewrite_entry(fixture, "Document.xml", |bytes| {
        let mut source = std::str::from_utf8(bytes).unwrap().to_owned();
        for name in ["Arbitrary", "Inverted"] {
            let open = format!("<Property name=\"{name}\" type=\"App::PropertyBool\"");
            let at = source.find(&open).unwrap();
            let value = at + source[at..].find("\"false\"").unwrap();
            source.replace_range(value..value + 7, "\"true\"");
        }
        source.into_bytes()
    });
    let result = decode(bytes);
    assert_valid_document(result.ir());
    assert_eq!(
        value_and_anchors(result.ir(), "Length"),
        (Some(30.0), vec![[-15.0, 5.0], [15.0, 5.0]])
    );
    let (_, shown) = presentation(result.ir(), "Length");
    assert_eq!(shown.text.as_deref(), Some("%.2w"));
    assert!(matches!(
        &shown.form,
        Some(PresentationForm::Dimension(display)) if display.negated == Some(true)
    ));
}

#[test]
fn an_inverted_angle_shows_the_rest_of_the_turn() {
    use crate::test_support::test_archive::rewrite_entry;
    let fixture =
        include_bytes!("../../../../corpus/freecad_fcstd/fixtures/techdraw-dimensions.FCStd");
    let bytes = rewrite_entry(fixture, "Document.xml", |bytes| {
        let mut source = std::str::from_utf8(bytes).unwrap().to_owned();
        let data = source.find("<ObjectData").unwrap();
        let object = data + source[data..].find("<Object name=\"Angle\"").unwrap();
        let open = "<Property name=\"Inverted\" type=\"App::PropertyBool\"";
        let at = object + source[object..].find(open).unwrap();
        let value = at + source[at..].find("\"false\"").unwrap();
        source.replace_range(value..value + 7, "\"true\"");
        source.into_bytes()
    });
    let result = decode(bytes);
    assert_valid_document(result.ir());
    let (_, angle) = dimension(result.ir(), "Angle");
    assert_eq!(angle.angle_selection, Some(AngleSelection::Large));
    assert_eq!(
        value_and_anchors(result.ir(), "Angle").0,
        Some(1.5 * std::f64::consts::PI)
    );
}

#[test]
fn unsupported_template_and_absent_reference_cache_report_losses() {
    use crate::test_support::test_archive::rewrite_entry;
    let fixture = include_bytes!("../../../../corpus/freecad_fcstd/fixtures/techdraw.FCStd");
    let bytes = rewrite_entry(fixture, "techdraw-template.svg", |_| b"<svg/>".to_vec());
    let bytes = rewrite_entry(&bytes, "Length.SavedGeometry.0.brp", |_| Vec::new());
    let result = decode(bytes);
    assert_valid_document(result.ir());
    assert!(result
        .ir()
        .model
        .drawings
        .iter()
        .all(|drawing| match &drawing.definition {
            DrawingDefinition::Template(template) => template.geometry.is_none(),
            _ => true,
        }));
    assert_eq!(value_and_anchors(result.ir(), "Length").0, None);
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.message.contains("SVG remains in its asset")));
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.message.contains("states no value and no anchors")));
}

#[test]
fn dimension_measurements_follow_changed_saved_reference_geometry() {
    let result = decode(
        include_bytes!("../../../../corpus/freecad_fcstd/fixtures/techdraw-variants.FCStd")
            .to_vec(),
    );
    assert_valid_document(result.ir());
    assert_authored_fixture_shape_measures(result.ir(), "techdraw-variants", 42.0, 11.0);
    for (name, kind, expected) in [
        ("Length", HORIZONTAL, 42.0),
        ("Euclidean", DISTANCE, 42.0),
        ("Vertical", VERTICAL, 10.0),
        ("Radius", RADIUS, 11.0),
        ("Diameter", DIAMETER, 22.0),
        ("Angle", ANGLE, std::f64::consts::FRAC_PI_2),
    ] {
        assert_kind(result.ir(), name, &kind);
        assert_eq!(
            value_and_anchors(result.ir(), name).0,
            Some(expected),
            "{name}"
        );
    }
    for (name, source, position, scale, direction, rotation) in [
        ("Front", "Box", [65.0, 180.0], 2.0, [0.0, -1.0, 0.0], 0.0),
        (
            "TriangleView",
            "Triangle",
            [105.0, 148.5],
            2.0,
            [0.0, 0.0, 1.0],
            0.0,
        ),
        (
            "Circular",
            "Cylinder",
            [105.0, 148.5],
            1.0,
            [0.0, 0.0, 1.0],
            0.0,
        ),
    ] {
        assert_authored_view(
            result.ir(),
            name,
            source,
            position,
            scale,
            direction,
            rotation,
        );
    }
    for (name, position, references, anchors) in [
        (
            "Length",
            [65.0, 160.0],
            &[("Front", &["Edge3"][..])][..],
            &[[-21.0, 5.0], [21.0, 5.0]][..],
        ),
        (
            "Euclidean",
            [90.0, 160.0],
            &[("Front", &["Edge3"][..])][..],
            &[[-21.0, 5.0], [21.0, 5.0]][..],
        ),
        (
            "Vertical",
            [90.0, 160.0],
            &[("Front", &["Edge1"][..])][..],
            &[[21.0, -5.0], [21.0, 5.0]][..],
        ),
        (
            "Radius",
            [140.0, 200.0],
            &[("Circular", &["Edge0"][..])][..],
            &[[0.0, 0.0], [11.0, 0.0]][..],
        ),
        (
            "Diameter",
            [140.0, 200.0],
            &[("Circular", &["Edge0"][..])][..],
            &[[-11.0, 0.0], [11.0, 0.0]][..],
        ),
        (
            "Angle",
            [140.0, 200.0],
            &[("Front", &["Edge1"][..]), ("Front", &["Edge3"][..])][..],
            &[][..],
        ),
    ] {
        assert_authored_dimension(result.ir(), name, position, references, anchors);
    }
}

#[test]
fn display_size_carriers_do_not_become_physical_text_heights() {
    use crate::test_support::test_archive::rewrite_entry;
    let fixture = include_bytes!("../../../../corpus/freecad_fcstd/fixtures/techdraw.FCStd");
    let bytes = rewrite_entry(fixture, "Document.xml", |bytes| {
        let source = std::str::from_utf8(bytes).unwrap();
        let old = "name=\"TextSize\" type=\"App::PropertyLength\"";
        assert!(source.contains(old));
        source
            .replace(old, "name=\"TextSize\" type=\"App::PropertyFloat\"")
            .into_bytes()
    });
    let result = decode(bytes);
    assert_valid_document(result.ir());
    let (note, shown) = presentation(result.ir(), "Note");
    let style = shown.text_style.as_ref().unwrap();
    assert!(style.height.is_none());
    assert_eq!(style.font_family.as_deref(), Some("osifont"));
    assert!(note
        .native_options
        .keys()
        .any(|key| key.as_str() == "fcstd:TextSize"));
}

#[test]
fn value_and_anchors_need_no_view_scale() {
    use crate::test_support::test_archive::rewrite_entry;
    let fixture = include_bytes!("../../../../corpus/freecad_fcstd/fixtures/techdraw.FCStd");
    let bytes = rewrite_entry(fixture, "Document.xml", |bytes| {
        let source = std::str::from_utf8(bytes).unwrap();
        source
            .replace("name=\"Scale\"", "name=\"NativeScale\"")
            .into_bytes()
    });
    let result = decode(bytes);
    assert_valid_document(result.ir());
    assert_eq!(
        value_and_anchors(result.ir(), "Length"),
        (Some(30.0), vec![[-15.0, 5.0], [15.0, 5.0]])
    );
}

#[test]
fn stale_saved_references_do_not_override_current_source_geometry() {
    use crate::test_support::test_archive::rewrite_entry;
    use std::io::{Cursor, Read};
    let original = include_bytes!("../../../../corpus/freecad_fcstd/fixtures/techdraw.FCStd");
    let mut archive = zip::ZipArchive::new(Cursor::new(original)).unwrap();
    let mut stale = Vec::new();
    archive
        .by_name("Length.SavedGeometry.0.brp")
        .unwrap()
        .read_to_end(&mut stale)
        .unwrap();
    let current =
        include_bytes!("../../../../corpus/freecad_fcstd/fixtures/techdraw-variants.FCStd");
    let bytes = rewrite_entry(current, "Length.SavedGeometry.0.brp", |_| stale.clone());
    let result = decode(bytes);
    assert_valid_document(result.ir());
    assert_eq!(value_and_anchors(result.ir(), "Length"), (None, Vec::new()));
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.message.contains("#Length")
            && loss.message.contains("states no value and no anchors")));
}

#[test]
fn asymmetric_saved_reference_y_is_reflected_into_the_view_frame() {
    let result = decode(
        include_bytes!("../../../../corpus/freecad_fcstd/fixtures/techdraw-variants.FCStd")
            .to_vec(),
    );
    assert_valid_document(result.ir());
    assert_kind(result.ir(), "TriangleBase", &DISTANCE);
    assert_eq!(value_and_anchors(result.ir(), "TriangleBase").0, Some(40.0));
    assert_authored_dimension(
        result.ir(),
        "TriangleBase",
        [80.0, 100.0],
        &[("TriangleView", &["Edge0"][..])],
        &[[-20.0, -5.0], [20.0, -5.0]],
    );
}

#[test]
fn custom_dimension_labels_keep_precedence_during_exact_evaluation() {
    use crate::test_support::test_archive::rewrite_entry;
    let fixture = include_bytes!("../../../../corpus/freecad_fcstd/fixtures/techdraw.FCStd");
    for (label, expected) in [("Distance", Some(30.0)), ("Radius", None)] {
        let bytes = rewrite_entry(fixture, "Document.xml", |bytes| {
            let source = std::str::from_utf8(bytes).unwrap();
            let selected = "<Property name=\"Type\" type=\"App::PropertyEnumeration\">\n                    <Integer value=\"1\"/>";
            assert!(source.contains(selected));
            source.replace(selected, &format!("{selected}<CustomEnumList count=\"2\"><Enum value=\"DistanceY\"/><Enum value=\"{label}\"/></CustomEnumList>")).into_bytes()
        });
        let result = decode(bytes);
        assert_valid_document(result.ir());
        let name = "Length";
        assert_eq!(value_and_anchors(result.ir(), name).0, expected);
        assert_kind(
            result.ir(),
            name,
            if label == "Distance" {
                &DISTANCE
            } else {
                &RADIUS
            },
        );
        assert_eq!(
            result
                .report()
                .losses
                .iter()
                .filter(|loss| loss.code.local_code()
                    == "drawing.dimension-geometry-not-transferred"
                    && loss.message.contains("#Length"))
                .count(),
            usize::from(expected.is_none())
        );
    }
}

#[test]
fn physical_text_and_upstream_sheet_fields_have_one_owner() {
    let result =
        decode(include_bytes!("../../../../corpus/freecad_fcstd/fixtures/techdraw.FCStd").to_vec());
    assert_valid_document(result.ir());
    let (_, note) = presentation(result.ir(), "Note");
    let style = note.text_style.as_ref().unwrap();
    assert_eq!(style.height.unwrap().get(), 5.0);
    assert_eq!(style.font_family.as_deref(), Some("osifont"));
    let page = sheet(result.ir(), "Page");
    assert!(page.size.is_none());
    assert_eq!(
        page.template.as_ref(),
        Some(&drawing(result.ir(), "Template").id)
    );
    let template = template(result.ir(), "Template");
    let fields = &template.fields;
    assert_eq!(fields.len(), 1);
    assert_eq!(fields[0].name.as_str(), "Title");
    assert_eq!(fields[0].value, "Synthetic box");
    assert_eq!(
        template.geometry.as_ref().unwrap().texts[0].text,
        fields[0].value
    );
    let front = view(result.ir(), "Front");
    assert_eq!(front.x_direction.unwrap().as_raw(), &[1.0, 0.0, 0.0]);
}

#[test]
fn custom_measurement_modes_cannot_reuse_the_builtin_numeric_gate() {
    use crate::test_support::test_archive::rewrite_entry;
    let fixture = include_bytes!("../../../../corpus/freecad_fcstd/fixtures/techdraw.FCStd");
    let bytes = rewrite_entry(fixture, "Document.xml", |bytes| {
        let source = std::str::from_utf8(bytes).unwrap();
        let selected = "<Property name=\"MeasureType\" type=\"App::PropertyEnumeration\">\n                    <Integer value=\"1\"/>";
        assert!(source.contains(selected));
        source.replace(selected, &format!("{selected}<CustomEnumList count=\"2\"><Enum value=\"Projected\"/><Enum value=\"True\"/></CustomEnumList>")).into_bytes()
    });
    let result = decode(bytes);
    assert_valid_document(result.ir());
    assert_eq!(value_and_anchors(result.ir(), "Length"), (None, Vec::new()));
    assert_eq!(
        result
            .report()
            .losses
            .iter()
            .filter(
                |loss| loss.code.local_code() == "drawing.dimension-geometry-not-transferred"
                    && loss.message.contains("#Length")
            )
            .count(),
        1
    );
}

#[test]
fn a_zero_horizontal_axis_stays_native_with_an_explicit_loss() {
    use crate::test_support::test_archive::rewrite_entry;
    let fixture = include_bytes!("../../../../corpus/freecad_fcstd/fixtures/techdraw.FCStd");
    let bytes = rewrite_entry(fixture, "Document.xml", |bytes| {
        let source = std::str::from_utf8(bytes).unwrap();
        let axis = "<Property name=\"XDirection\" type=\"App::PropertyVector\">\n                    <PropertyVector valueX=\"1.0000000000000000\"";
        assert!(source.contains(axis));
        source
            .replace(axis, &axis.replace("valueX=\"1.", "valueX=\"0."))
            .into_bytes()
    });
    let result = decode(bytes);
    assert_valid_document(result.ir());
    assert!(view(result.ir(), "Front").x_direction.is_none());
    assert!(result
        .report()
        .losses
        .iter()
        .any(
            |loss| loss.code.local_code() == "drawing.view-axis-not-transferred"
                && loss.message.contains("#Front")
        ));
    let (value, anchors) = value_and_anchors(result.ir(), "Length");
    assert_eq!(value, None);
    assert_eq!(anchors, Vec::<[f64; 2]>::new());
}

#[test]
fn dimension_text_position_survives_without_a_view_reference() {
    use crate::test_support::test_archive::archive_entries;

    for runtime in [
        "TechDraw::DrawViewDimension",
        "TechDraw::DrawViewDimExtent",
        "TechDraw::LandmarkDimension",
    ] {
        for reference in [
            "",
            r#"<Property name="References2D" type="App::PropertyLinkSubList"><LinkSubList count="0"/></Property>"#,
            r#"<Property name="References2D" type="App::PropertyLinkSubList"><LinkSubList count="1"><Link obj="View" sub="Edge1"/></LinkSubList></Property>"#,
        ] {
            for positioned in [false, true] {
                let coordinates = if positioned {
                    r#"<Property name="X" type="App::PropertyDistance"><Float value="17"/></Property><Property name="Y" type="App::PropertyDistance"><Float value="-9"/></Property>"#
                } else {
                    ""
                };
                let count = usize::from(!reference.is_empty()) + usize::from(positioned) * 2;
                let document = format!(
                    r#"<Document SchemaVersion="4" FileVersion="1"><Objects Count="3"><Object type="TechDraw::DrawPage" name="Page"/><Object type="TechDraw::DrawViewPart" name="View"/><Object type="{runtime}" name="Dimension"/></Objects><ObjectData Count="3"><Object name="Page"><Properties Count="1"><Property name="Views" type="App::PropertyLinkList"><LinkList count="2"><Link value="View"/><Link value="Dimension"/></LinkList></Property></Properties></Object><Object name="View"><Properties Count="3"><Property name="X" type="App::PropertyDistance"><Float value="50"/></Property><Property name="Y" type="App::PropertyDistance"><Float value="60"/></Property><Property name="Scale" type="App::PropertyFloat"><Float value="2"/></Property></Properties></Object><Object name="Dimension"><Properties Count="{count}">{reference}{coordinates}</Properties></Object></ObjectData></Document>"#
                );
                let result = decode(archive_entries(&[("Document.xml", document.as_bytes())]));
                let ir = result.ir();
                assert_valid_document(ir);
                let linked = reference.contains("Edge1");
                let host = drawing(ir, if linked { "View" } else { "Page" });
                let (_, shown) = presentation(ir, "Dimension");
                assert_eq!(
                    shown.placement,
                    Some(Placement::Drawing {
                        on: host.id.clone(),
                        at: if positioned {
                            cadmpeg_ir::units::FiniteVector::new([17.0, -9.0])
                        } else {
                            None
                        },
                        rotation: None,
                    }),
                    "{runtime} {reference} {positioned}"
                );
                assert_eq!(
                    shown.anchor,
                    positioned.then_some(cadmpeg_ir::pmi::TextAnchor::CENTER)
                );
                assert!(matches!(shown.form, Some(PresentationForm::Dimension(_))));
                assert_eq!(
                    dimension(ir, "Dimension").1.dimension,
                    if runtime == "TechDraw::DrawViewDimExtent" {
                        PmiDimensionKind::Extent
                    } else {
                        PmiDimensionKind::Linear
                    }
                );
                assert_eq!(
                    result
                        .report()
                        .losses
                        .iter()
                        .filter(|loss| {
                            loss.code.local_code() == "drawing.annotation-position-frame-assumed"
                        })
                        .count(),
                    usize::from(positioned && !linked)
                );
            }
        }
    }
}

#[test]
fn a_dimension_with_no_resolved_view_reads_x_y_in_the_listing_frame() {
    use crate::test_support::test_archive::archive_entries;

    let coordinates = r#"<Property name="X" type="App::PropertyDistance"><Float value="17"/></Property><Property name="Y" type="App::PropertyDistance"><Float value="-9"/></Property>"#;
    let flat = |links: &str, count: usize| {
        format!(
            r#"<Property name="References2D" type="App::PropertyLinkSubList"><LinkSubList count="{count}">{links}</LinkSubList></Property>"#
        )
    };
    let cases = [
        ("no link", String::new(), "Page"),
        ("missing view", flat(r#"<Link obj="Gone" sub="Edge1"/>"#, 1), "Page"),
        ("template", flat(r#"<Link obj="Template" sub=""/>"#, 1), "Page"),
        (
            "other document",
            r#"<Property name="References2D" type="App::PropertyXLinkSubList"><XLinkSubList count="1"><XLink file="Other.FCStd" name="View" sub="Edge1"/></XLinkSubList></Property>"#.to_owned(),
            "Page",
        ),
        (
            "model edge",
            r#"<Property name="References3D" type="App::PropertyLinkSubList"><LinkSubList count="1"><Link obj="Body" sub="Edge2"/></LinkSubList></Property>"#.to_owned(),
            "Page",
        ),
        ("clip", String::new(), "Clip"),
    ];
    for (case, reference, expected) in cases {
        let count = usize::from(!reference.is_empty()) + 2;
        let clipped = expected == "Clip";
        let (clip_views, page_views) = if clipped {
            (
                r#"<LinkList count="1"><Link value="Dimension"/></LinkList>"#,
                r#"<LinkList count="3"><Link value="View"/><Link value="Clip"/><Link value="Dimension"/></LinkList>"#,
            )
        } else {
            (
                r#"<LinkList count="0"/>"#,
                r#"<LinkList count="2"><Link value="View"/><Link value="Dimension"/></LinkList>"#,
            )
        };
        let document = format!(
            r#"<Document SchemaVersion="4" FileVersion="1"><Objects Count="6"><Object type="TechDraw::DrawPage" name="Page"/><Object type="TechDraw::DrawSVGTemplate" name="Template"/><Object type="TechDraw::DrawViewClip" name="Clip"/><Object type="TechDraw::DrawViewPart" name="View"/><Object type="Part::Feature" name="Body"/><Object type="TechDraw::DrawViewDimension" name="Dimension"/></Objects><ObjectData Count="6"><Object name="Page"><Properties Count="2"><Property name="Template" type="App::PropertyLink"><Link value="Template"/></Property><Property name="Views" type="App::PropertyLinkList">{page_views}</Property></Properties></Object><Object name="Template"><Properties Count="0"/></Object><Object name="Clip"><Properties Count="1"><Property name="Views" type="App::PropertyLinkList">{clip_views}</Property></Properties></Object><Object name="View"><Properties Count="3"><Property name="X" type="App::PropertyDistance"><Float value="50"/></Property><Property name="Y" type="App::PropertyDistance"><Float value="60"/></Property><Property name="Scale" type="App::PropertyFloat"><Float value="2"/></Property></Properties></Object><Object name="Body"><Properties Count="0"/></Object><Object name="Dimension"><Properties Count="{count}">{reference}{coordinates}</Properties></Object></ObjectData></Document>"#
        );
        let result = decode(archive_entries(&[("Document.xml", document.as_bytes())]));
        let ir = result.ir();
        assert_valid_document(ir);
        let (shown_annotation, shown) = presentation(ir, "Dimension");
        assert_eq!(
            shown.placement,
            Some(Placement::Drawing {
                on: drawing(ir, expected).id.clone(),
                at: cadmpeg_ir::units::FiniteVector::new([17.0, -9.0]),
                rotation: None,
            }),
            "{case}"
        );
        for name in ["fcstd:X", "fcstd:Y"] {
            assert!(
                !shown_annotation.native_options.contains_key(name),
                "{case} {name}"
            );
            assert!(
                !dimension(ir, "Dimension")
                    .0
                    .native_options
                    .contains_key(name),
                "{case} {name}"
            );
        }
        let assumed = result
            .report()
            .losses
            .iter()
            .filter(|loss| loss.code.local_code() == "drawing.annotation-position-frame-assumed")
            .collect::<Vec<_>>();
        assert_eq!(assumed.len(), 1, "{case}");
        assert_eq!(
            assumed[0].code.taxonomy(),
            cadmpeg_ir::report::loss::LossTaxonomy::DecodeDiagnostic,
            "{case}"
        );
        if case == "model edge" {
            assert_eq!(dimension(ir, "Dimension").0.targets.len(), 1, "{case}");
        }
    }
}
