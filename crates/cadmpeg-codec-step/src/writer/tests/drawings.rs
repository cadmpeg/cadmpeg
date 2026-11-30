// SPDX-License-Identifier: Apache-2.0
//! Drawings in STEP export: what is written reads back, and what is not is
//! charged.

use std::f64::consts::FRAC_PI_2;
use std::io::Cursor;

use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::drawings::{
    Drawing, DrawingCurveGeometry, DrawingDefinition, DrawingId, Placed, Sheet, View,
};
use cadmpeg_ir::examples::unit_cube;
use cadmpeg_ir::pmi::{Placement, PmiDefinition, Presentation};
use cadmpeg_ir::report::export::ExportReport;
use cadmpeg_ir::CadIr;
use serde_json::Value;

use crate::export::write_step;
use crate::loss::StepLossCode;
use crate::{StepCodec, StepSchema, StepWriteOptions};

const TOLERANCE: f64 = 1.0e-9;

fn id(name: &str) -> String {
    format!("test:model:drawing#{name}")
}

fn drawing(name: &str, definition: &Value) -> Drawing {
    json::from_value(cadmpeg_core::json!({
        "id": id(name),
        "name": name,
        "definition": definition,
        "assets": [],
        "native_options": {},
        "source_settings": {},
    }))
    .unwrap_or_else(|error| panic!("{name}: {error}"))
}

/// The cube of 10 mm with a set of one sheet, which lists a view, and a group
/// turned a quarter turn with a view turned by another quarter.
fn document() -> CadIr {
    let mut ir = unit_cube().expect("unit cube fixture is admitted");
    let body = ir.geometry.bodies[0].id.clone();
    let shows = cadmpeg_core::json!([{"entity": {"kind": "body", "body": body.as_str()}}]);
    let curves = cadmpeg_core::json!([
        {"geometry": {"kind": "line", "start": [-5.0, 0.0], "end": [5.0, 1.0]}},
        {"geometry": {"kind": "circle", "center": [1.0, 2.0], "radius": 1.5}},
        {"geometry": {"kind": "ellipse", "center": [0.0, 0.0], "major": [1.0, 0.0],
            "radii": [3.0, 2.0], "range": [0.0, 1.0]}},
        {"geometry": {"kind": "polyline", "points": [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0]]}}
    ]);
    ir.model.drawings = vec![
        drawing(
            "Set",
            &cadmpeg_core::json!({"kind": "set", "number": "D-1", "revision": "A",
                "intended_scale": "1:2", "sheets": [{"sheet": id("Sheet"), "number": "7"}]}),
        ),
        drawing(
            "Sheet",
            &cadmpeg_core::json!({"kind": "sheet", "revision": "B", "template": id("Template"),
            "items": [
                {"drawing": id("Front"), "position": [50.0, 60.0], "rotation": FRAC_PI_2},
                {"drawing": id("Group"), "position": [100.0, 20.0], "rotation": FRAC_PI_2},
                {"drawing": id("Loose")}
            ]}),
        ),
        drawing(
            "Template",
            &cadmpeg_core::json!({"kind": "template", "size": {"width": 297.0, "height": 210.0},
                "fields": [{"name": "Title", "value": "Cube"}]}),
        ),
        drawing(
            "Front",
            &cadmpeg_core::json!({"kind": "view", "shows": shows, "scale": 2.0,
                "direction": [0.0, -1.0, 0.0], "x_direction": [1.0, 0.0, 0.0],
                "origin": {"x": 5.0, "y": 1.0, "z": 5.0}, "perspective": 80.0,
                "derivation": {"kind": "section", "origin": {"x": 0.0, "y": 4.0, "z": 0.0},
                    "normal": [0.0, -1.0, 0.0]},
                "edge_classes": {"hidden_hard": false, "hidden_smooth": false,
                    "hidden_seam": false, "hidden_iso": false},
                "curves": curves}),
        ),
        drawing(
            "Group",
            &cadmpeg_core::json!({"kind": "projection_group", "shows": shows, "scale": 0.5,
                "items": [{"drawing": id("Top"), "position": [10.0, 0.0], "rotation": FRAC_PI_2}]}),
        ),
        drawing(
            "Top",
            &cadmpeg_core::json!({"kind": "view", "shows": [], "direction": [0.0, 0.0, 1.0],
                "x_direction": [1.0, 0.0, 0.0], "edge_classes": {}, "curves": [
                    {"geometry": {"kind": "arc", "center": [1.0, 0.0], "radius": 5.0,
                        "start": [6.0, 0.0], "middle": [1.0, -5.0], "end": [-4.0, 0.0]}}]}),
        ),
        drawing(
            "Loose",
            &cadmpeg_core::json!({"kind": "view", "shows": [], "edge_classes": {}, "curves": []}),
        ),
    ];
    ir.model
        .drawings
        .sort_by(|left, right| left.id.cmp(&right.id));
    ir
}

fn note(ir: &mut CadIr, name: &str, placement: &Value) {
    let annotation = json::from_value(cadmpeg_core::json!({
        "id": format!("test:pmi:annotation#{name}"),
        "name": name,
        "targets": [],
        "definition": {"kind": "presentation", "text": name, "placement": placement,
            "anchor": {"horizontal": "center", "vertical": "middle"},
            "semantics": [], "curves": [], "assets": []},
        "native_options": {},
        "source_settings": {},
    }))
    .unwrap_or_else(|error| panic!("{name}: {error}"));
    ir.model.pmi.push(annotation);
    ir.model.pmi.sort_by(|left, right| left.id.cmp(&right.id));
}

fn write(ir: &CadIr, schema: StepSchema) -> (String, ExportReport) {
    let validation = cadmpeg_ir::validate_neutral(ir, Vec::new()).expect("checks");
    assert!(validation.is_ok(), "{:#?}", validation.findings);
    let mut output = Vec::new();
    let options = StepWriteOptions::default();
    let report = write_step(ir, &mut output, schema, &options).expect("write");
    (String::from_utf8(output).expect("STEP text"), report)
}

fn read(text: &str) -> CadIr {
    let result = StepCodec::default()
        .decode(&mut Cursor::new(text), &DecodeOptions::default())
        .expect("decode");
    let losses = result.report().losses.clone();
    let validation = cadmpeg_ir::validate_neutral(result.ir(), losses.clone()).expect("checks");
    assert!(validation.is_ok(), "{:#?}", validation.findings);
    let drawing = losses.iter().filter(|loss| {
        loss.code == StepLossCode::DrawingFactUnstated.kind()
            || loss.code == StepLossCode::PmiDrawingFrameUnstated.kind()
    });
    assert_eq!(drawing.collect::<Vec<_>>(), Vec::<&_>::new(), "{text}");
    result.into_parts().0
}

fn charged(report: &ExportReport, code: StepLossCode) -> Vec<&str> {
    let losses = report.losses.iter();
    let losses = losses.filter(|loss| loss.code == code.kind());
    losses.map(|loss| loss.message.as_str()).collect()
}

fn named<'a>(ir: &'a CadIr, name: &str) -> &'a Drawing {
    let mut drawings = ir.model.drawings.iter();
    drawings
        .find(|drawing| drawing.name.as_deref() == Some(name))
        .unwrap_or_else(|| panic!("{name}: {:#?}", ir.model.drawings))
}

fn sheet(ir: &CadIr) -> &Sheet {
    match &named(ir, "Sheet").definition {
        DrawingDefinition::Sheet(sheet) => sheet,
        other => panic!("{other:?}"),
    }
}

fn view<'a>(ir: &'a CadIr, name: &str) -> &'a View {
    match &named(ir, name).definition {
        DrawingDefinition::View(view) => view,
        other => panic!("{other:?}"),
    }
}

fn placed<'a>(ir: &'a CadIr, name: &str) -> &'a Placed {
    let id: &DrawingId = &named(ir, name).id;
    let mut items = sheet(ir).items.iter();
    items.find(|placed| placed.drawing == *id).expect(name)
}

fn near(left: &[f64], right: &[f64]) {
    assert_eq!(left.len(), right.len());
    for (left, right) in left.iter().zip(right) {
        assert!((left - right).abs() < TOLERANCE, "{left} {right}");
    }
}

#[test]
fn sheets_and_views_read_back() {
    for schema in [
        StepSchema::Ap203Edition2,
        StepSchema::Ap242Edition1,
        StepSchema::Ap242Edition2,
        StepSchema::Ap242Edition3,
    ] {
        let ir = document();
        let (text, _) = write(&ir, schema);
        let back = read(&text);
        let read_sheet = sheet(&back);
        assert_eq!(
            json::to_value(read_sheet.size).unwrap(),
            cadmpeg_core::json!({"width": 297.0, "height": 210.0})
        );
        assert_eq!(read_sheet.revision.as_ref().unwrap().as_str(), "B");
        let sets = back.model.drawings.iter();
        let mut sets = sets.filter_map(|drawing| match &drawing.definition {
            DrawingDefinition::Set(set) => Some(set),
            _ => None,
        });
        let set = sets.next().expect("set");
        assert_eq!(
            json::to_value(set).unwrap(),
            cadmpeg_core::json!({"number": "D-1", "revision": "A", "intended_scale": "1:2",
                "sheets": [{"sheet": named(&back, "Sheet").id.as_str(), "number": "7"}]})
        );
        // The group turns the place of its view, and its view with it.
        for (name, position, turn) in [
            ("Front", [50.0, 60.0], FRAC_PI_2),
            ("Top", [100.0, 30.0], 2.0 * FRAC_PI_2),
        ] {
            let placed = placed(&back, name);
            near(placed.position.unwrap().as_raw(), &position);
            near(&[placed.rotation.unwrap().get().abs()], &[turn]);
        }
        assert_eq!(placed(&back, "Loose").position, None);

        let (front, stated) = (view(&back, "Front"), view(&ir, "Front"));
        near(&[front.scale.unwrap().get()], &[2.0]);
        near(&[front.perspective.unwrap().get()], &[80.0]);
        let origin = front.origin.unwrap().get();
        near(&[origin.x, origin.y, origin.z], &[5.0, 1.0, 5.0]);
        for (read, stated) in [
            (front.direction, stated.direction),
            (front.x_direction, stated.x_direction),
        ] {
            near(read.unwrap().as_raw(), stated.unwrap().as_raw());
        }
        assert_eq!(front.derivation, stated.derivation);
        assert_eq!(front.edge_classes, stated.edge_classes);
        assert_eq!(front.shows.len(), 1);
        assert_eq!(
            front
                .curves
                .iter()
                .map(|curve| &curve.geometry)
                .collect::<Vec<_>>(),
            stated
                .curves
                .iter()
                .map(|curve| &curve.geometry)
                .collect::<Vec<_>>()
        );
        // The view of a group takes the scale and the shape of the group, and
        // the point under its origin is the centre of what it shows.
        let top = view(&back, "Top");
        near(&[top.scale.unwrap().get()], &[0.5]);
        assert_eq!(top.shows, front.shows);
        let origin = top.origin.unwrap().get();
        near(&[origin.x, origin.y, origin.z], &[5.0, 5.0, 5.0]);
        // The arc keeps its way around.
        let [arc] = top.curves.as_slice() else {
            panic!("{:#?}", top.curves);
        };
        let DrawingCurveGeometry::Arc {
            start, middle, end, ..
        } = &arc.geometry
        else {
            panic!("{arc:?}");
        };
        near(start.as_raw(), &[6.0, 0.0]);
        near(middle.as_raw(), &[1.0, -5.0]);
        near(end.as_raw(), &[-4.0, 0.0]);
        assert!(view(&back, "Loose").direction.is_none());
        // The curves of a view are no presentations.
        assert!(back.model.pmi.is_empty(), "{:#?}", back.model.pmi);
    }
}

#[test]
fn what_a_drawing_loses_is_charged() {
    let (_, report) = write(&document(), StepSchema::Ap242Edition3);
    let holds = |code: StepLossCode, what: &str, name: &str| {
        let messages = charged(&report, code);
        assert!(
            messages
                .iter()
                .any(|message| message.contains(what) && message.contains(&id(name))),
            "{what}: {messages:#?}"
        );
    };
    let omitted = StepLossCode::DrawingPresentationRecordsOmitted;
    holds(omitted, "no projection group", "Group");
    holds(omitted, "no template", "Template");
    let reduced = StepLossCode::DrawingReduced;
    holds(reduced, "the part of a product", "Front");
    holds(reduced, "does not state the axes", "Loose");
    holds(reduced, "the name of a set", "Set");
    let assumed = StepLossCode::DrawingCameraAssumed;
    holds(assumed, "window", "Front");
    holds(assumed, "model point at its origin", "Top");
}

#[test]
fn a_protocol_with_no_drawings_charges_them_all() {
    for schema in [StepSchema::Ap203Edition1, StepSchema::Ap214] {
        let ir = document();
        let (text, report) = write(&ir, schema);
        assert!(!text.contains("DRAWING_SHEET_REVISION"));
        assert!(!text.contains("PRESENTATION_VIEW"));
        let code = StepLossCode::DrawingPresentationRecordsOmitted;
        let messages = charged(&report, code);
        let [message] = messages.as_slice() else {
            panic!("{messages:#?}");
        };
        for drawing in &ir.model.drawings {
            assert!(message.contains(drawing.id.as_str()), "{message}");
        }
    }
}

#[test]
fn a_sheet_without_a_size_is_charged_with_its_views() {
    let mut ir = document();
    for drawing in &mut ir.model.drawings {
        if let DrawingDefinition::Template(template) = &mut drawing.definition {
            template.size = None;
        }
    }
    let (text, report) = write(&ir, StepSchema::Ap242Edition3);
    assert!(!text.contains("DRAWING_SHEET_REVISION"));
    let messages = charged(&report, StepLossCode::DrawingPresentationRecordsOmitted);
    for (what, name) in [("states no size", "Sheet"), ("on no sheet", "Front")] {
        assert!(
            messages
                .iter()
                .any(|message| message.contains(what) && message.contains(&id(name))),
            "{what}: {messages:#?}"
        );
    }
}

#[test]
fn a_sheet_without_a_number_gets_one() {
    let mut ir = document();
    for drawing in &mut ir.model.drawings {
        if let DrawingDefinition::Set(set) = &mut drawing.definition {
            set.sheets[0].number = None;
        }
    }
    let (text, report) = write(&ir, StepSchema::Ap242Edition3);
    assert!(text.contains("DRAWING_SHEET_REVISION_USAGE("));
    let messages = charged(&report, StepLossCode::DrawingReduced);
    assert!(
        messages
            .iter()
            .any(|message| message.contains("made-up number")),
        "{messages:#?}"
    );
    read(&text);
}

#[test]
fn notes_on_a_drawing_read_back_in_the_frame_of_the_sheet() {
    let mut ir = document();
    let on = |name: &str, at: [f64; 2], rotation: f64| {
        cadmpeg_core::json!({"kind": "drawing",
            "value": {"on": id(name), "at": at, "rotation": rotation}})
    };
    note(&mut ir, "on-sheet", &on("Sheet", [10.0, 20.0], 0.0));
    note(&mut ir, "on-front", &on("Front", [3.0, 4.0], 0.25));
    note(&mut ir, "on-group", &on("Group", [5.0, 0.0], 0.0));
    note(
        &mut ir,
        "offset",
        &cadmpeg_core::json!({"kind": "annotation",
            "value": {"on": "test:pmi:annotation#on-front", "at": [1.0, 1.0]}}),
    );
    let (text, report) = write(&ir, StepSchema::Ap242Edition3);
    assert_eq!(
        charged(&report, StepLossCode::PmiAnnotationNotWritten),
        Vec::<&str>::new()
    );
    let back = read(&text);
    let presentation = |name: &str| -> &Presentation {
        let mut annotations = back.model.pmi.iter();
        let annotation = annotations
            .find(|annotation| annotation.name.as_deref() == Some(name))
            .unwrap_or_else(|| panic!("{name}: {:#?}", back.model.pmi));
        match &annotation.definition {
            PmiDefinition::Presentation(presentation) => presentation,
            other => panic!("{other:?}"),
        }
    };
    for (name, area, at, rotation) in [
        ("on-sheet", "Sheet", [10.0, 20.0], 0.0),
        // A view's sheet frame has the axes of the sheet.
        ("on-front", "Front", [3.0, 4.0], 0.25),
        // A quarter turn of the group about its origin.
        ("on-group", "Sheet", [100.0, 25.0], FRAC_PI_2),
        ("offset", "Front", [4.0, 5.0], 0.0),
    ] {
        let presentation = presentation(name);
        assert_eq!(presentation.text.as_deref(), Some(name));
        assert!(presentation.anchor.is_some());
        let Some(Placement::Drawing {
            on,
            at: read,
            rotation: turn,
        }) = &presentation.placement
        else {
            panic!("{name}: {presentation:?}");
        };
        assert_eq!(*on, named(&back, area).id, "{name}");
        near(read.unwrap().as_raw(), &at);
        near(
            &[turn.map_or(0.0, cadmpeg_ir::scalar::Angle::get)],
            &[rotation],
        );
    }
}
