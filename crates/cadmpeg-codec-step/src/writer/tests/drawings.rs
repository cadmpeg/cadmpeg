// SPDX-License-Identifier: Apache-2.0
//! Drawings in STEP export: what is written reads back, and what is not is
//! charged.

use std::f64::consts::FRAC_PI_2;

use cadmpeg_core::serde_erase::json;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::drawings::{
    Drawing, DrawingCurveGeometry, DrawingDefinition, Placed, Sheet, View, ViewDerivation,
};
use cadmpeg_ir::examples::unit_cube;
use cadmpeg_ir::geometry::analytic::{HyperbolaCurve, SphereSurface};
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::ids::DrawingId;
use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::pmi::{Placement, PmiDefinition, Presentation};
use cadmpeg_ir::products::{Occurrence, ProductDefinition, Storage};
use cadmpeg_ir::report::export::ExportReport;
use cadmpeg_ir::report::Severity;
use cadmpeg_ir::scalar::ParameterInterval;
use cadmpeg_ir::topology::{EdgeCarrier, FaceLoops};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;
use cadmpeg_ir::ExternalDocument;
use serde_json::Value;

use crate::export::write_step;
use crate::loss::StepLossCode;
use crate::test_support::assert_valid;
use crate::test_support::exchange::decode_source;
use crate::test_support::two_cubes::append_second_cube;
use crate::{StepSchema, StepWriteOptions};

mod saved;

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
    assert_valid(ir);
    let mut output = Vec::new();
    let options = StepWriteOptions::default();
    let report = write_step(ir, &mut output, schema, &options).expect("write");
    (String::from_utf8(output).expect("STEP text"), report)
}

fn read(text: &str) -> CadIr {
    let result = decode_source(text);
    let losses = result.report().losses.clone();
    assert_valid(result.ir());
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
        let top = view(&back, "Top");
        near(&[top.scale.unwrap().get()], &[0.5]);
        assert_eq!(top.shows, front.shows);
        assert!(text.contains("CAMERA_MODEL_D3('origin assumed',"));
        assert!(text.contains("CARTESIAN_POINT('',(5.,5.,5.))"));
        assert_eq!(top.origin, None);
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
    holds(reduced, "does not state the axes", "Loose");
    holds(reduced, "the name of a set", "Set");
    let assumed = StepLossCode::DrawingCameraAssumed;
    holds(assumed, "window", "Front");
    holds(assumed, "model point at its origin", "Top");
    for code in [reduced, assumed] {
        let mut losses = report.losses.iter();
        let loss = losses.find(|loss| loss.code == code.kind()).expect("loss");
        assert_eq!(loss.severity, Severity::Warning);
    }
}

#[test]
fn a_protocol_with_no_drawings_charges_them_all() {
    for schema in [
        StepSchema::Ap203Edition1,
        StepSchema::Ap203Edition2,
        StepSchema::Ap214,
    ] {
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
fn one_sheet_of_a_set_has_the_blank_number() {
    let mut ir = document();
    for drawing in &mut ir.model.drawings {
        if let DrawingDefinition::Set(set) = &mut drawing.definition {
            set.sheets[0].number = None;
        }
    }
    let (text, report) = write(&ir, StepSchema::Ap242Edition3);
    assert!(!is_charged(&report, "made-up number"));
    let back = read(&text);
    let numbers = |ir: &CadIr| {
        let drawings = ir.model.drawings.iter();
        let sets = drawings.filter_map(|drawing| match &drawing.definition {
            DrawingDefinition::Set(set) => Some(&set.sheets),
            _ => None,
        });
        let sheets = sets.flatten().map(|sheet| sheet.number.clone());
        sheets.collect::<Vec<_>>()
    };
    assert_eq!(numbers(&back), [None]);

    let mut second = named(&ir, "Sheet").clone();
    second.id = DrawingId::mint(id("Second")).expect("identity");
    ir.model.drawings.push(second);
    ir.model
        .drawings
        .sort_by(|left, right| left.id.cmp(&right.id));
    for drawing in &mut ir.model.drawings {
        if let DrawingDefinition::Set(set) = &mut drawing.definition {
            let mut sheet = set.sheets[0].clone();
            sheet.sheet = DrawingId::mint(id("Second")).expect("identity");
            set.sheets.push(sheet);
        }
    }
    let (text, report) = write(&ir, StepSchema::Ap242Edition3);
    assert!(is_charged(&report, "made-up number"));
    let mut numbers = numbers(&read(&text));
    numbers.sort();
    assert_eq!(numbers, [None, NonBlankString::new("1")]);
}

fn is_charged(report: &ExportReport, what: &str) -> bool {
    let codes = [
        StepLossCode::DrawingReduced,
        StepLossCode::DrawingCameraAssumed,
    ];
    let mut messages = codes.into_iter().flat_map(|code| charged(report, code));
    messages.any(|message| message.contains(what))
}

fn write_loose(ir: &CadIr) -> (String, ExportReport) {
    let mut output = Vec::new();
    let options = StepWriteOptions::default();
    let schema = StepSchema::Ap242Edition3;
    let report = write_step(ir, &mut output, schema, &options).expect("write");
    (String::from_utf8(output).expect("STEP text"), report)
}

fn two_bodies() -> CadIr {
    let mut ir = document();
    let first = ir.geometry.bodies.len();
    append_second_cube(&mut ir);
    let definitions = ir.model.product_definitions.iter_mut();
    for root in definitions.filter(|definition| definition.is_root()) {
        let bodies = ir.geometry.bodies[first..].iter();
        root.bodies.extend(bodies.map(|body| body.id.clone()));
        root.bodies.sort();
    }
    ir
}

fn record<'t>(text: &'t str, entity: &str) -> &'t str {
    let opening = format!(" = {entity}(");
    let mut records = text.lines().filter_map(|line| line.split_once(&opening));
    let (_, parameters) = records.next().unwrap_or_else(|| panic!("{entity}: {text}"));
    assert!(records.next().is_none(), "{entity}: {text}");
    parameters
}

#[test]
fn a_camera_shows_the_shown_bodies_alone() {
    let (text, report) = write_loose(&two_bodies());
    assert!(is_charged(&report, "the product of what it shows"));
    let (_, items) = record(&text, "SHAPE_REPRESENTATION")
        .split_once(",(")
        .expect("items");
    let (items, _) = items.split_once(')').expect("items");
    assert!(!items.contains(','), "{items}");
    let solid = format!("{items} = MANIFOLD_SOLID_BREP(");
    assert!(text.contains(&solid), "{text}");
    assert!(!text.contains("SHAPE_REPRESENTATION_RELATIONSHIP"));

    let result = decode_source(text);
    let ir = result.ir();
    assert_eq!(ir.geometry.bodies.len(), 2);
    let front = view(ir, "Front");
    assert!(front.shows.is_empty(), "{front:#?}");
    assert!(front.direction.is_some() && front.scale.is_some());
    assert!(named(ir, "Front").unstated.is_some());
}

#[test]
fn a_camera_of_all_the_bodies_shows_the_product() {
    let (text, report) = write(&document(), StepSchema::Ap242Edition3);
    assert!(!is_charged(&report, "the product of what it shows"));
    assert!(!text.contains(" = SHAPE_REPRESENTATION("));
}

fn assembly(levels: usize, shows: &Value) -> CadIr {
    let mut ir = document();
    let definition_id = |level: usize| {
        ProductDefinitionId::mint(format!("test:model:product-definition#{level:03}"))
            .expect("identity")
    };
    let occurrence_id = |level: usize, side: usize| {
        OccurrenceId::mint(format!("test:model:occurrence#{level:03}-{side}")).expect("identity")
    };
    let mut definitions = Vec::new();
    for level in 0..=levels {
        let mut definition = if level == 0 {
            ProductDefinition::root(definition_id(0), ExternalDocument::default())
        } else {
            ProductDefinition::new(definition_id(level), Storage::Embedded)
        };
        definition.label = Some(format!("{level}"));
        if level == levels {
            definition.bodies = vec![ir.geometry.bodies[0].id.clone()];
        } else {
            definition.occurrences = vec![occurrence_id(level, 0), occurrence_id(level, 1)];
            for (side, x) in [0.0, 20.0].into_iter().enumerate() {
                let mut rows = Transform::identity().affine_rows();
                rows[0][3] = x;
                let placement = Transform::affine(rows).expect("placement");
                let child = definition_id(level + 1);
                ir.model.occurrences.push(Occurrence::new(
                    occurrence_id(level, side),
                    child,
                    Some(placement),
                ));
            }
        }
        definitions.push(definition);
    }
    ir.model.product_definitions = definitions;
    for drawing in &mut ir.model.drawings {
        if let DrawingDefinition::View(view) = &mut drawing.definition {
            view.shows = if drawing.name.as_deref() == Some("Loose") {
                Vec::new()
            } else {
                json::from_value(shows.clone()).expect("shows")
            };
        }
    }
    ir
}

#[test]
fn the_extent_of_a_shared_subassembly_is_taken_once() {
    let shows = cadmpeg_core::json!([{"entity": {"kind": "product",
        "product": "test:model:product-definition#000"}}]);
    let (text, _) = write_loose(&assembly(40, &shows));
    let centre = "CARTESIAN_POINT('',(405.,5.,5.))";
    assert!(text.contains(centre), "{text}");
}

#[test]
fn a_view_of_an_occurrence_has_no_camera() {
    let shows = cadmpeg_core::json!([{"entity": {"kind": "occurrence",
        "occurrence": "test:model:occurrence#000-0"}}]);
    let (text, report) = write_loose(&assembly(1, &shows));
    assert!(is_charged(&report, "has no items of its own"));
    assert!(!text.contains("CAMERA_MODEL"));
}

#[test]
fn a_section_with_no_plane_has_no_camera() {
    let mut ir = document();
    for drawing in &mut ir.model.drawings {
        if let DrawingDefinition::View(view) = &mut drawing.definition {
            if let Some(ViewDerivation::Section { origin, normal, .. }) = &mut view.derivation {
                (*origin, *normal) = (None, None);
            }
        }
    }
    let (text, report) = write(&ir, StepSchema::Ap242Edition3);
    assert!(is_charged(
        &report,
        "does not state the plane of its section"
    ));
    assert!(!text.contains("CAMERA_MODEL_D3_MULTI_CLIPPING"));
    let back = read(&text);
    let front = view(&back, "Front");
    assert!(front.direction.is_none() && front.shows.is_empty());
    assert_eq!(front.curves.len(), 4);
    assert!(view(&back, "Top").direction.is_some());
}

fn domed() -> CadIr {
    let mut ir = document();
    let sphere = SphereSurface::try_new(
        Point3::new(5.0, 5.0, -990.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        1000.0,
    )
    .expect("sphere");
    let mut faces = ir.geometry.faces.iter();
    let top = faces
        .find(|face| face.name.as_deref() == Some("top face"))
        .expect("top face");
    let mut surfaces = ir.geometry.surfaces.iter_mut();
    let surface = surfaces
        .find(|surface| surface.id == top.surface)
        .expect("surface");
    surface.geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(sphere));
    ir
}

#[test]
fn the_assumed_origin_is_the_centre_of_what_lies_on_the_part() {
    let (text, _) = write_loose(&domed());
    assert!(text.contains("CARTESIAN_POINT('',(5.,5.,5.))"), "{text}");
    let mut ir = domed();
    for face in &mut ir.geometry.faces {
        if face.name.as_deref() == Some("top face") {
            face.loops = FaceLoops::unspecified(Vec::new());
        }
    }
    let (text, _) = write_loose(&ir);
    assert!(text.contains("CARTESIAN_POINT('',(5.,5.,-990.))"), "{text}");
}

#[test]
fn a_drawn_curve_is_in_a_set() {
    let (text, _) = write(&document(), StepSchema::Ap242Edition3);
    let mut occurrences = 0;
    for line in text.lines() {
        if !line.contains("ANNOTATION_CURVE_OCCURRENCE()") {
            continue;
        }
        occurrences += 1;
        let (_, item) = line.rsplit_once("),").expect("item");
        let (item, _) = item.split_once(')').expect("item");
        let set = format!("{item} = GEOMETRIC_CURVE_SET(");
        assert!(text.contains(&set), "{line}");
    }
    assert_eq!(occurrences, 5);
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
        ("on-front", "Front", [3.0, 4.0], 0.25),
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

fn edit_views(ir: &mut CadIr, edit: impl Fn(&mut View)) {
    for drawing in &mut ir.model.drawings {
        if let DrawingDefinition::View(view) = &mut drawing.definition {
            edit(view);
        }
    }
}

#[test]
fn a_view_of_another_state_has_no_camera() {
    let mut ir = document();
    let body = ir.geometry.bodies[0].id.clone();
    let shows = cadmpeg_core::json!([{
        "entity": {"kind": "body", "body": body.as_str()},
        "state": {"of": {"kind": "tool", "value": "test:model:feature#tool"}},
    }]);
    edit_views(&mut ir, |view| {
        view.shows = json::from_value(shows.clone()).expect("shows");
    });
    let (text, report) = write_loose(&ir);
    assert!(is_charged(&report, "has no items of its own"));
    assert!(!text.contains("CAMERA_MODEL"), "{text}");
}

#[test]
fn the_planes_of_a_detail_are_measured_from_its_own_origin() {
    let mut ir = document();
    let detail = drawing(
        "Loose",
        &cadmpeg_core::json!({"kind": "view", "shows": [], "scale": 1.0,
            "direction": [0.0, 0.0, 1.0], "x_direction": [1.0, 0.0, 0.0],
            "origin": {"x": 5.0, "y": 5.0, "z": 100.0},
            "derivation": {"kind": "detail", "of": id("Top"), "center": [0.0, 0.0], "radius": 2.0},
            "edge_classes": {}, "curves": []}),
    );
    let mut drawings = ir.model.drawings.iter_mut();
    let id = detail.id.clone();
    *drawings.find(|row| row.id == id).expect("a view") = detail;
    let (text, _) = write_loose(&ir);
    let mut volumes = text.lines().filter(|line| line.contains("= VIEW_VOLUME("));
    assert!(
        volumes.any(|line| line.contains(",0.,-86.,.T.,-104.,.F.,")),
        "{text}"
    );
}

#[test]
fn a_view_of_an_assembly_measures_what_its_nested_overrides_leave() {
    let shows = cadmpeg_core::json!([{"entity": {"kind": "product",
        "product": "test:model:product-definition#000"}}]);
    let mut ir = assembly(2, &shows);
    let (text, _) = write_loose(&ir);
    assert!(text.contains("CARTESIAN_POINT('',(25.,5.,5.))"), "{text}");
    let suppressed = json::from_value(cadmpeg_core::json!({
        "path": [{"occurrence": {"kind": "occurrence", "value": "test:model:occurrence#001-1"}}],
        "suppressed": true,
    }))
    .expect("nested override");
    let mut occurrences = ir.model.occurrences.iter_mut();
    let second = occurrences.find(|row| row.id.as_str() == "test:model:occurrence#000-1");
    second.expect("occurrence").overrides.push(suppressed);
    let (text, _) = write_loose(&ir);
    assert!(text.contains("CARTESIAN_POINT('',(15.,5.,5.))"), "{text}");
}

#[test]
fn a_body_with_a_hyperbolic_edge_has_a_camera() {
    let mut ir = document();
    let edge = &mut ir.geometry.edges[0];
    let curve = edge.curve().expect("a curve").clone();
    let range = ParameterInterval::new([0.0, 1.0]).expect("range");
    edge.carrier = EdgeCarrier::Bounded(curve.clone(), range);
    let mut curves = ir.geometry.curves.iter_mut();
    let curve = curves.find(|row| row.id == curve).expect("the curve");
    curve.geometry = CurveGeometry::Solved(SolvedCurveGeometry::Hyperbola(
        HyperbolaCurve::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            1.0,
            1.0,
        )
        .expect("hyperbola"),
    ));
    let (text, report) = write_loose(&ir);
    assert!(!is_charged(&report, "the extent of what it shows"));
    assert_eq!(text.matches("CAMERA_IMAGE_3D_WITH_SCALE()").count(), 2);
}

#[test]
fn a_camera_image_that_overflows_after_scaling_is_charged() {
    let mut ir = document();
    edit_views(&mut ir, |view| {
        view.scale = cadmpeg_ir::scalar::PositiveReal::new(1.0e308);
        view.curves.clear();
    });
    let (text, report) = write_loose(&ir);
    assert!(!text.contains("CAMERA_IMAGE_3D_WITH_SCALE"));
    assert!(!charged(&report, StepLossCode::DrawingReduced).is_empty());
}
