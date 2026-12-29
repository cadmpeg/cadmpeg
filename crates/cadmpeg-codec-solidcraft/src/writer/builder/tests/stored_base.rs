// SPDX-License-Identifier: Apache-2.0
//! Stored base imports, parallel line distances, and face offset planes.
//!
//! Pure assertions run without `solidcraft-cli`. Evaluation runs when the
//! binary is present, and fails when `SOLIDCRAFT_CLI` names a missing file.

use super::*;
use crate::test_support::with_expr;
use crate::test_support::{solidcraft_cli, without_assumed_joints};
use cadmpeg_ir::design::feature::StoredOrigin;
use cadmpeg_ir::design::ops::body::TransformMode;
use cadmpeg_ir::design::ops::sketch::DefiningRole;
use cadmpeg_ir::design::options::{NativeOption, Targets};
use cadmpeg_ir::topology::BodyKind;
use cadmpeg_test_support::solidcraft::feature;
use std::io::{Cursor, Read};

fn exporter() -> crate::StepExporter {
    crate::writer::import::test_step_exporter
}

fn close(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() < 0.05,
        "actual {actual} expected {expected}"
    );
}

pub(super) fn stored(bodies: Vec<cadmpeg_ir::ids::BodyId>) -> FeatureOperation {
    FeatureOperation::Stored {
        bodies: Some(bodies),
        tessellations: Vec::new(),
        origin: StoredOrigin::Base {},
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }
}

pub(super) fn remember_records(ir: &mut CadIr, feature: &str, records: cadmpeg_ir::brep::Topology) {
    ir.design.evaluations.push(Evaluation {
        content: Some(StateContent {
            base: StateBase::Empty,
            delta: StateDelta {
                records,
                ..Default::default()
            },
        }),
        ..Evaluation::new(
            format!("synthetic:test:evaluation#{feature}")
                .try_into()
                .unwrap(),
            ir.design.scopes[0].definition.clone(),
            Evaluated::State(Position::After(Member::Feature(design::feature_id(
                feature,
            )))),
            EvaluationStatus::Current,
        )
    });
}

fn remember_after(ir: &mut CadIr, feature: &str) {
    remember_records(ir, feature, ir.geometry.clone());
}

pub(super) fn box_geometry(size: [f64; 3], origin: [f64; 3]) -> cadmpeg_ir::brep::Topology {
    let [sx, sy, sz] = size;
    let [ox, oy, oz] = origin;
    let corners = [
        [ox, oy, oz],
        [ox + sx, oy, oz],
        [ox + sx, oy + sy, oz],
        [ox, oy + sy, oz],
        [ox, oy, oz + sz],
        [ox + sx, oy, oz + sz],
        [ox + sx, oy + sy, oz + sz],
        [ox, oy + sy, oz + sz],
    ];
    let faces = cadmpeg_test_support::polyhedron::box_faces([0, 1, 2, 3, 4, 5, 6, 7]);
    let refs: Vec<_> = faces.iter().map(<[usize; 4]>::as_slice).collect();
    cadmpeg_test_support::polyhedron::polyhedron(&corners, &refs)
        .unwrap()
        .geometry
}

pub(super) fn retarget(geometry: &mut cadmpeg_ir::brep::Topology, body: &cadmpeg_ir::ids::BodyId) {
    let old = geometry.bodies[0].id.clone();
    geometry.bodies[0].id = body.clone();
    for region in &mut geometry.regions {
        if region.body == old {
            region.body = body.clone();
        }
    }
}

pub(super) fn append_body(
    ir: &mut CadIr,
    mut geometry: cadmpeg_ir::brep::Topology,
) -> cadmpeg_ir::ids::BodyId {
    let id = geometry.bodies[0].id.clone();
    ir.geometry.points.append(&mut geometry.points);
    ir.geometry.vertices.append(&mut geometry.vertices);
    ir.geometry.curves.append(&mut geometry.curves);
    ir.geometry.surfaces.append(&mut geometry.surfaces);
    ir.geometry.edges.append(&mut geometry.edges);
    ir.geometry.coedges.append(&mut geometry.coedges);
    ir.geometry.loops.append(&mut geometry.loops);
    ir.geometry.faces.append(&mut geometry.faces);
    ir.geometry.shells.append(&mut geometry.shells);
    ir.geometry.regions.append(&mut geometry.regions);
    ir.geometry.bodies.append(&mut geometry.bodies);
    ir.model.product_definitions[0].bodies.push(id.clone());
    id
}

fn cut_target(body: cadmpeg_ir::ids::BodyId) -> Boolean {
    Boolean::Apply {
        op: BooleanOp::Cut,
        targets: Some(Targets::Selected(Selection::new(
            Anchor::Input,
            Picks::Named(
                Members::new(vec![Picked {
                    resolved: Some(vec![EntityRef::Body(body)]),
                    ..Picked::new(PickTarget::Native { within: None })
                }])
                .unwrap(),
            ),
        ))),
    }
}

fn extents(report: &Value) -> [f64; 3] {
    let body = &report["bodies"][0];
    let min = &body["bbox"]["min"];
    let max = &body["bbox"]["max"];
    [0, 1, 2].map(|axis| max[axis].as_f64().unwrap() - min[axis].as_f64().unwrap())
}

fn volumes(report: &Value) -> Vec<f64> {
    let mut values: Vec<f64> = report["bodies"]
        .as_array()
        .unwrap()
        .iter()
        .map(|body| body["volume_mm3"].as_f64().unwrap())
        .collect();
    values.sort_by(f64::total_cmp);
    values
}

fn strip_cache(bytes: &[u8]) -> Vec<u8> {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes.to_vec())).unwrap();
    let mut out = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for index in 0..archive.len() {
        let mut file = archive.by_index(index).unwrap();
        let name = file.name().unwrap().into_owned();
        if name.starts_with("cache/") {
            continue;
        }
        out.start_file(
            name,
            zip::write::SimpleFileOptions::default().compression_method(file.compression()),
        )
        .unwrap();
        std::io::copy(&mut file, &mut out).unwrap();
    }
    out.finish().unwrap().into_inner()
}

fn cache_names(bytes: &[u8]) -> Vec<String> {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes.to_vec())).unwrap();
    (0..archive.len())
        .filter_map(|index| {
            let name = archive
                .by_index(index)
                .unwrap()
                .name()
                .unwrap()
                .into_owned();
            name.starts_with("cache/").then_some(name)
        })
        .collect()
}

fn reopen_without_cache(name: &str, bytes: &[u8]) -> Option<Value> {
    let cli = solidcraft_cli()?;
    let pid = std::process::id();
    let input = std::env::temp_dir().join(format!("solidcraft-{name}-in-{pid}.sc"));
    let saved = std::env::temp_dir().join(format!("solidcraft-{name}-saved-{pid}.sc"));
    std::fs::write(&input, bytes).unwrap();
    let output = std::process::Command::new(cli)
        .args([
            "run",
            "--in",
            &input.to_string_lossy(),
            "--save",
            &saved.to_string_lossy(),
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{name} save failed {}\n{}\n{}",
        output.status,
        String::from_utf8_lossy(&output.stderr),
        String::from_utf8_lossy(&output.stdout)
    );
    let saved_bytes = std::fs::read(&saved).unwrap();
    assert!(
        !cache_names(&saved_bytes).is_empty(),
        "{name} save wrote no cache"
    );
    let stripped = strip_cache(&saved_bytes);
    assert!(cache_names(&stripped).is_empty());
    eval_bytes(&format!("{name}-reopen"), &stripped)
}

fn cube_bbox(report: &Value) {
    let body = report["bodies"]
        .as_array()
        .unwrap()
        .iter()
        .find(|body| (body["volume_mm3"].as_f64().unwrap() - 1000.0).abs() < 0.05)
        .expect("cube");
    let min = &body["bbox"]["min"];
    let max = &body["bbox"]["max"];
    for axis in 0..3 {
        close(min[axis].as_f64().unwrap(), 0.0);
        close(max[axis].as_f64().unwrap(), 10.0);
    }
}

#[test]
fn stored_refusals_name_the_missing_input() {
    let mut ir = design::cube();
    let body = ir.geometry.bodies[0].id.clone();
    design::push_feature(&mut ir, "Base", stored(vec![body.clone()]));
    ir.design.scopes[0].current.clear();
    assert!(refusal(document(&ir, Encoding::Json, None)).contains("STEP export is unavailable"));

    let mut tessellated = stored(vec![body.clone()]);
    let FeatureOperation::Stored { tessellations, .. } = &mut tessellated else {
        panic!("stored");
    };
    tessellations.push("synthetic:test:tessellation#mesh".try_into().unwrap());
    design::feature(&mut ir, "Base").definition.operation = tessellated;
    ir.design.scopes[0].current.clear();
    assert!(refusal(document(&ir, Encoding::Json, Some(exporter()))).contains("tessellations"));

    design::feature(&mut ir, "Base").definition.operation = stored(Vec::new());
    let FeatureOperation::Stored { bodies, .. } =
        &mut design::feature(&mut ir, "Base").definition.operation
    else {
        panic!("stored");
    };
    *bodies = None;
    ir.design.scopes[0].current.clear();
    assert!(refusal(document(&ir, Encoding::Json, Some(exporter()))).contains("no bodies"));

    let mut options = NativeOptions::new();
    options.insert(
        cadmpeg_ir::codec_name!("f3d:kept"),
        NativeOption::Bool(Dimension::Literal(true)),
    );
    design::feature(&mut ir, "Base").definition.operation = FeatureOperation::Stored {
        bodies: Some(vec![body.clone()]),
        tessellations: Vec::new(),
        origin: StoredOrigin::Base {},
        native_options: options,
        source_settings: NativeOptions::new(),
    };
    ir.design.scopes[0].current.clear();
    assert!(refusal(document(&ir, Encoding::Json, Some(exporter()))).contains("native options"));

    design::feature(&mut ir, "Base").definition.operation = stored(vec![body.clone(), body]);
    ir.design.scopes[0].current.clear();
    assert!(refusal(document(&ir, Encoding::Json, Some(exporter()))).contains("repeats a body"));

    design::feature(&mut ir, "Base").definition.operation =
        stored(vec![ir.geometry.bodies[0].id.clone()]);
    ir.geometry.bodies[0].kind = BodyKind::Wire;
    ir.design.scopes[0].current.clear();
    assert!(
        refusal(document(&ir, Encoding::Json, Some(exporter()))).contains("not a solid or a sheet")
    );
}

#[test]
fn a_sheet_stored_body_is_an_import() {
    let mut ir = design::cube();
    let body = ir.geometry.bodies[0].id.clone();
    ir.geometry.bodies[0].kind = BodyKind::Sheet;
    design::push_feature(&mut ir, "Base", stored(vec![body]));
    let (output, _, imported, _, losses) = document(&ir, Encoding::Json, Some(exporter())).unwrap();
    assert!(!imported);
    assert!(losses.is_empty(), "{losses:?}");
    assert_eq!(output["features"][0]["type"], "import");
    assert_eq!(output["features"][0]["name"], "Base");
    assert_eq!(output["features"][0]["body_names"], json!(["Body1"]));
}

#[test]
fn suppressed_stored_import_does_not_advance_body_counter() {
    let mut ir = design::cube();
    let body = ir.geometry.bodies[0].id.clone();
    design::push_feature(&mut ir, "Base", stored(vec![body]));
    remember_after(&mut ir, "Base");
    design::feature(&mut ir, "Base").suppressed = Some(Dimension::Literal(true));
    design::push_sketch(
        &mut ir,
        "Sketch",
        design::frame(UnitVector3::Z_AXIS),
        design::polygon(&[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]]),
    );
    design::push_extrusion(&mut ir, "Pad", "Sketch", Boolean::NewBody, 10.0);
    let target = Boolean::Apply {
        op: BooleanOp::Cut,
        targets: Some(Targets::Selected(design::picked(
            PickTarget::FeatureResult(design::feature_id("Pad")),
        ))),
    };
    design::push_extrusion(&mut ir, "Cut", "Sketch", target, 4.0);
    let (output, _, imported, _, losses) = document(&ir, Encoding::Json, Some(exporter())).unwrap();
    assert!(!imported);
    assert!(losses.iter().all(|loss| {
        loss.code != crate::loss::SolidcraftLossCode::WriterHistoryStepFallback.kind()
    }));
    assert_eq!(feature(&output, "Base")["suppressed"], json!(true));
    assert_eq!(feature(&output, "Cut")["targets"], json!(["Body1"]));
}

#[test]
fn a_stored_solid_imports_the_cube_in_both_encodings() {
    let mut ir = design::cube();
    let body = ir.geometry.bodies[0].id.clone();
    design::push_feature(&mut ir, "Base", stored(vec![body]));
    let (json_doc, json_blobs, imported, _, losses) =
        document(&ir, Encoding::Json, Some(exporter())).unwrap();
    assert!(!imported);
    assert!(json_blobs.is_empty());
    assert!(losses.is_empty(), "{losses:?}");
    assert_eq!(json_doc["features"][0]["type"], "import");
    assert_eq!(json_doc["features"][0]["name"], "Base");
    assert_eq!(json_doc["features"][0]["body_names"], json!(["Body1"]));
    assert!(json_doc["features"][0]["step"]
        .as_str()
        .unwrap()
        .starts_with("ISO-10303-21;"));
    let written = exported(&ir, Encoding::Json, exporter());
    assert!(written
        .notes
        .iter()
        .any(|note| note == "feature outcomes: 0 live native, 1 stored import"));
    let container = exported(&ir, Encoding::Container, exporter());
    let mut archive = zip::ZipArchive::new(Cursor::new(&container.bytes)).unwrap();
    let mut text = String::new();
    archive
        .by_name(DOCUMENT_MEMBER)
        .unwrap()
        .read_to_string(&mut text)
        .unwrap();
    let document: Value = serde_json::from_str(&text).unwrap();
    let path = document["features"][0]["step_blob"].as_str().unwrap();
    let mut bytes = Vec::new();
    archive
        .by_name(path)
        .unwrap()
        .read_to_end(&mut bytes)
        .unwrap();
    assert_eq!(
        path,
        format!("blobs/{}.step", cadmpeg_ir::hash::sha256_hex(&bytes))
    );
    if let Some(report) = eval_cli("stored-json", &json_doc) {
        assert_eq!(volumes(&report), vec![1000.0]);
        cube_bbox(&report);
    }
    if let Some(report) = eval_bytes("stored-container", &container.bytes) {
        assert_eq!(volumes(&report), vec![1000.0]);
        cube_bbox(&report);
    }
    if let Some(report) = reopen_without_cache("stored-reopen", &container.bytes) {
        assert_eq!(volumes(&report), vec![1000.0]);
        cube_bbox(&report);
    }
}

#[test]
fn a_stored_base_keeps_a_later_cut_live() {
    let mut ir = design::cube();
    let body = ir.geometry.bodies[0].id.clone();
    design::push_feature(&mut ir, "Base", stored(vec![body.clone()]));
    remember_after(&mut ir, "Base");
    let mut replacement = box_geometry([20.0, 20.0, 20.0], [0.0, 0.0, 0.0]);
    retarget(&mut replacement, &body);
    ir.geometry = replacement;
    ir.model.product_definitions[0].bodies = vec![body.clone()];
    design::push_sketch(
        &mut ir,
        "Sketch",
        design::frame(UnitVector3::Z_AXIS),
        design::polygon(&[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]]),
    );
    design::push_extrusion(&mut ir, "Cut", "Sketch", cut_target(body), 4.0);
    let depth = design::push_length::<Length>(&mut ir, "Cut", "d", 4.0);
    let extrude = design::extrude(&mut ir, "Cut");
    let Some(Span::Between { end, .. }) = &mut extrude.span else {
        panic!("span");
    };
    **end = Limit::Amount(depth);
    let (output, _, imported, _, losses) = document(&ir, Encoding::Json, Some(exporter())).unwrap();
    assert!(!imported);
    assert!(losses.iter().all(|loss| {
        loss.code != crate::loss::SolidcraftLossCode::WriterHistoryStepFallback.kind()
    }));
    assert_eq!(feature(&output, "Base")["type"], "import");
    assert_eq!(feature(&output, "Base")["body_names"], json!(["Body1"]));
    assert_eq!(feature(&output, "Cut")["operation"], "cut");
    assert_eq!(feature(&output, "Cut")["targets"], json!(["Body1"]));
    assert_eq!(feature(&output, "Cut")["extent"]["distance"], "d");
    let Some(report) = eval_cli("stored-cut", &output) else {
        return;
    };
    close(volumes(&report)[0], 600.0);
    let Some(edited) = eval_cli("stored-cut-d", &with_expr(&output, "d", "6 mm")) else {
        return;
    };
    close(volumes(&edited)[0], 400.0);
}

#[test]
fn a_stored_feature_without_a_prior_state_fails_closed() {
    let mut ir = design::cube();
    let body = ir.geometry.bodies[0].id.clone();
    design::push_feature(&mut ir, "Base", stored(vec![body.clone()]));
    design::push_sketch(
        &mut ir,
        "Sketch",
        design::frame(UnitVector3::Z_AXIS),
        design::polygon(&[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]]),
    );
    design::push_extrusion(&mut ir, "Cut", "Sketch", cut_target(body), 4.0);
    ir.design.scopes[0].current.clear();
    let message = refusal(document(&ir, Encoding::Json, Some(exporter())));
    assert!(message.contains("pre-modification"), "{message}");
}

fn no_export(_: &CadIr) -> Result<Vec<u8>, CodecError> {
    panic!("the writer exports a body of a timeline that it refuses");
}

#[test]
fn no_stored_body_is_exported_for_a_timeline_that_is_refused() {
    let mut ir = design::cube();
    let body = ir.geometry.bodies[0].id.clone();
    design::push_feature(&mut ir, "Base", stored(vec![body]));
    remember_after(&mut ir, "Base");
    design::push_feature(&mut ir, "Empty", stored(Vec::new()));
    ir.design.scopes[0].current.clear();
    let message = refusal(document(&ir, Encoding::Json, Some(no_export)));
    assert!(message.contains("no bodies"), "{message}");
}

#[test]
fn a_stored_feature_without_a_state_is_refused_before_a_later_feature() {
    let mut ir = design::cube();
    let body = ir.geometry.bodies[0].id.clone();
    design::push_feature(&mut ir, "Base", stored(vec![body]));
    design::push_feature(&mut ir, "Empty", stored(Vec::new()));
    ir.design.scopes[0].current.clear();
    let message = refusal(document(&ir, Encoding::Json, Some(no_export)));
    assert!(message.contains("pre-modification"), "{message}");
}

/// A stored feature whose state is not current, and a copy of its body, behind
/// which the writer does not count bodies.
fn push_unexportable_base_and_copy(ir: &mut CadIr, component: Option<ProductDefinitionId>) {
    let body = ir.geometry.bodies[0].id.clone();
    design::push_feature(ir, "Base", stored(vec![body]));
    remember_after(ir, "Base");
    ir.design.evaluations.last_mut().unwrap().status = EvaluationStatus::Stale;
    let mut copy = translate("Base");
    let FeatureOperation::TransformBodies(transform) = &mut copy else {
        panic!("transform");
    };
    transform.mode = Some(TransformMode::Copy {
        count: Some(Dimension::Literal(1)),
        divisions: None,
    });
    design::push_feature(ir, "Copy", copy);
    remember_after(ir, "Copy");
    for name in ["Base", "Copy"] {
        design::feature(ir, name).component.clone_from(&component);
    }
}

#[test]
fn a_cut_begins_at_the_first_stored_feature_that_cannot_be_exported() {
    let mut ir = design::cube();
    push_unexportable_base_and_copy(&mut ir, None);
    let late = append_body(&mut ir, box_geometry([4.0, 4.0, 4.0], [50.0, 0.0, 0.0]));
    design::push_feature(&mut ir, "Late", stored(vec![late]));
    remember_after(&mut ir, "Late");
    let built = built_document(&ir, Encoding::Json, Some(exporter())).unwrap();
    assert_eq!(names_of(&built.document), ["Import1", "Late"]);
    assert_eq!((built.frozen_imports, built.stored_imports), (1, 1));
}

#[test]
fn a_component_stays_live_beside_a_stored_feature_that_cannot_be_exported() {
    use super::assembly_unlock::{add_root_cube, assembly_cube};

    let (mut ir, part) = assembly_cube(false);
    add_root_cube(&mut ir);
    let root = ir.geometry.bodies[1].id.clone();
    push_unexportable_base_and_copy(&mut ir, Some(part));
    design::push_feature(&mut ir, "Late", stored(vec![root]));
    remember_after(&mut ir, "Late");
    let built = built_document(&ir, Encoding::Json, Some(exporter())).unwrap();
    assert_eq!(names_of(&built.document), ["Import1", "Late"]);
    assert_eq!((built.frozen_imports, built.stored_imports), (1, 1));
}

#[test]
fn a_component_without_an_import_stays_live_where_an_earlier_one_can_be_frozen() {
    use super::assembly_unlock::{add_root_cube, assembly_cube};

    let (mut ir, part) = assembly_cube(false);
    add_root_cube(&mut ir);
    push_unexportable_base_and_copy(&mut ir, Some(part));
    design::push_sketch(
        &mut ir,
        "Sketch",
        design::frame(UnitVector3::Z_AXIS),
        design::polygon(&[[0.0, 0.0], [2.0, 0.0], [2.0, 2.0], [0.0, 2.0]]),
    );
    design::push_extrusion(&mut ir, "Boss", "Sketch", Boolean::NewBody, 2.0);
    let late = append_body(&mut ir, box_geometry([4.0, 4.0, 4.0], [50.0, 0.0, 0.0]));
    design::push_feature(&mut ir, "Late", stored(vec![late]));
    remember_after(&mut ir, "Late");

    let boss = ir.geometry.bodies[1].id.clone();
    let region = ir.geometry.regions.iter().find(|it| it.body == boss);
    let mut second = region.unwrap().clone();
    second.id = "synthetic:test:region#second".try_into().unwrap();
    ir.geometry.regions.push(second);

    let built = built_document(&ir, Encoding::Json, Some(exporter())).unwrap();
    assert_eq!(
        names_of(&built.document),
        ["Import1", "Sketch", "Boss", "Late"]
    );
    assert_eq!((built.frozen_imports, built.stored_imports), (1, 1));
}

#[test]
fn two_stored_features_use_distinct_step_blobs() {
    let mut ir = design::cube();
    let first = ir.geometry.bodies[0].id.clone();
    design::push_feature(&mut ir, "Base", stored(vec![first]));
    remember_after(&mut ir, "Base");
    let second = append_body(&mut ir, box_geometry([20.0, 20.0, 5.0], [30.0, 0.0, 0.0]));
    design::push_feature(&mut ir, "Boss", stored(vec![second]));
    let (output, blobs, imported, _, losses) =
        document(&ir, Encoding::Container, Some(exporter())).unwrap();
    assert!(!imported);
    assert!(losses.is_empty(), "{losses:?}");
    assert_eq!(blobs.len(), 2);
    assert_ne!(blobs[0].0, blobs[1].0);
    assert!(blobs.iter().all(|(path, bytes)| {
        path == &format!("blobs/{}.step", cadmpeg_ir::hash::sha256_hex(bytes))
    }));
    assert_eq!(feature(&output, "Base")["body_names"], json!(["Body1"]));
    assert_eq!(feature(&output, "Boss")["body_names"], json!(["Body2"]));
    assert_ne!(
        feature(&output, "Base")["id"],
        feature(&output, "Boss")["id"]
    );
    let written = exported(&ir, Encoding::Container, exporter());
    assert!(written
        .notes
        .iter()
        .any(|note| { note == "feature outcomes: 0 live native, 2 stored imports" }));
    if let Some(report) = eval_bytes("stored-two", &written.bytes) {
        let found = volumes(&report);
        assert_eq!(found.len(), 2, "{found:?}");
        close(found[0], 1000.0);
        close(found[1], 2000.0);
    }
}

fn distance_plate(lock_top: bool) -> Value {
    let mut ir = design::cube();
    design::push_sketch(
        &mut ir,
        "Sketch",
        design::frame(UnitVector3::Z_AXIS),
        design::polygon(&[[0.0, 0.0], [20.0, 0.0], [20.0, 5.0], [0.0, 5.0]]),
    );
    for (name, at, before, after) in [
        ("p0", [0.0, 0.0], "Sketch-3", "Sketch-0"),
        ("p1", [20.0, 0.0], "Sketch-0", "Sketch-1"),
        ("p2", [20.0, 5.0], "Sketch-1", "Sketch-2"),
        ("p3", [0.0, 5.0], "Sketch-2", "Sketch-3"),
    ] {
        design::push_defining_point(
            &mut ir,
            "Sketch",
            name,
            at,
            &[(before, DefiningRole::End), (after, DefiningRole::Start)],
        );
    }
    let line = |key: &str| cadmpeg_ir::design::ops::sketch::Operand::Entity(design::entity_id(key));
    design::push_constraint(
        &mut ir,
        "Sketch",
        "bottom",
        cadmpeg_ir::design::ops::sketch::SketchRelation::Horizontal {
            a: line("Sketch-0"),
            b: None,
        },
    );
    design::push_constraint(
        &mut ir,
        "Sketch",
        "width",
        cadmpeg_ir::design::ops::sketch::SketchRelation::Length {
            of: vec![design::entity_id("Sketch-0")],
            value: Dimension::Literal(Length::new(20.0).unwrap()),
        },
    );
    if lock_top {
        design::push_constraint(
            &mut ir,
            "Sketch",
            "top",
            cadmpeg_ir::design::ops::sketch::SketchRelation::Horizontal {
                a: line("Sketch-2"),
                b: None,
            },
        );
    }
    for (name, key) in [("right", "Sketch-1"), ("left", "Sketch-3")] {
        design::push_constraint(
            &mut ir,
            "Sketch",
            name,
            cadmpeg_ir::design::ops::sketch::SketchRelation::Vertical {
                a: line(key),
                b: None,
            },
        );
    }
    let gap = design::push_length::<Length>(&mut ir, "Sketch", "d", 5.0);
    design::push_constraint(
        &mut ir,
        "Sketch",
        "gap",
        cadmpeg_ir::design::ops::sketch::SketchRelation::Distance {
            a: line("Sketch-0"),
            b: line("Sketch-2"),
            along: None,
            doubled: None,
            value: gap,
        },
    );
    design::push_extrusion(&mut ir, "Extrude", "Sketch", Boolean::NewBody, 10.0);
    let (output, _, imported, _, losses) = document(&ir, Encoding::Json, None).unwrap();
    assert!(!imported);
    assert!(losses.is_empty(), "{losses:?}");
    let kinds: Vec<_> = output["features"][0]["sketch"]["constraints"]
        .as_array()
        .unwrap()
        .iter()
        .map(|constraint| constraint["type"].as_str().unwrap())
        .collect();
    if lock_top {
        assert_eq!(
            kinds,
            [
                "horizontal",
                "length",
                "horizontal",
                "vertical",
                "vertical",
                "point_line_distance"
            ]
        );
    } else {
        assert_eq!(
            kinds,
            [
                "horizontal",
                "length",
                "vertical",
                "vertical",
                "parallel",
                "point_line_distance"
            ]
        );
    }
    assert_eq!(
        output["features"][0]["sketch"]["constraints"]
            .as_array()
            .unwrap()
            .last()
            .unwrap()["param"],
        "d"
    );
    output
}

#[test]
fn parallel_line_distance_edits_the_gap() {
    for (lock_top, name) in [(true, "line-gap-horizontal"), (false, "line-gap-parallel")] {
        let output = distance_plate(lock_top);
        let Some(report) = eval_cli(name, &output) else {
            continue;
        };
        close(volumes(&report)[0], 1000.0);
        let Some(edited) = eval_cli(&format!("{name}-d"), &with_expr(&output, "d", "8 mm")) else {
            continue;
        };
        assert_eq!(edited["bodies"].as_array().unwrap().len(), 1);
        close(volumes(&edited)[0], 1600.0);
        let mut size = extents(&edited);
        size.sort_by(f64::total_cmp);
        close(size[0], 8.0);
        close(size[1], 10.0);
        close(size[2], 20.0);
    }
}

fn face_offset_plate() -> Value {
    let mut ir = design::cube();
    design::push_sketch(
        &mut ir,
        "Sketch1",
        design::frame(UnitVector3::Z_AXIS),
        design::polygon(&[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]]),
    );
    design::push_extrusion(&mut ir, "Extrude1", "Sketch1", Boolean::NewBody, 10.0);
    let height = design::push_length::<Length>(&mut ir, "Extrude1", "h", 10.0);
    let extrude = design::extrude(&mut ir, "Extrude1");
    let Some(Span::Between { end, .. }) = &mut extrude.span else {
        panic!("span");
    };
    **end = Limit::Amount(height);
    let offset = design::push_length::<Length>(&mut ir, "Plane", "off", 4.0);
    let mut input = plane_input(
        Relation::Offset,
        PickTarget::Entity(TopoName::Generated {
            kind: NameKind::Face,
            feature: design::feature_id("Extrude1"),
            role: Some(GenerationRole::End),
            generator: None,
            index: None,
        }),
        Some(ScalarDimension::Length(offset)),
        None,
    );
    let Some(InputReference::Picks(selection)) = &mut input.reference else {
        panic!("pick");
    };
    let Picks::Named(picks) = &mut selection.picks else {
        panic!("picks");
    };
    let mut picks = picks.clone().into_vec();
    picks[0].witness = Some(witness_at([1.0, 2.0, 10.0]));
    selection.picks = Picks::Named(Members::new(picks).unwrap());
    push_plane(
        &mut ir,
        construction(
            vec![input],
            Some(plane_value(
                [1.0, 2.0, 14.0],
                UnitVector3::Z_AXIS,
                UnitVector3::X_AXIS,
            )),
        ),
    );
    design::push_sketch(
        &mut ir,
        "Sketch2",
        FrameValue {
            origin: point3(1.0, 2.0, 14.0),
            x_axis: UnitVector3::X_AXIS,
            y_axis: UnitVector3::Y_AXIS,
            z_axis: UnitVector3::Z_AXIS,
        },
        design::polygon(&[[1.0, 1.0], [3.0, 1.0], [3.0, 3.0], [1.0, 3.0]]),
    );
    let sketch = ir
        .design
        .sketches
        .iter_mut()
        .find(|sketch| sketch.id == design::sketch_id("Sketch2"))
        .unwrap();
    let SketchPlane::Placed(plane) = &mut sketch.plane else {
        panic!("plane");
    };
    plane.inputs = vec![plane_input(
        Relation::Coincident,
        PickTarget::Datum {
            feature: design::feature_id("Plane"),
            part: None,
        },
        None,
        None,
    )];
    design::push_extrusion(&mut ir, "Extrude2", "Sketch2", Boolean::NewBody, 2.0);
    let (output, _, imported, _, losses) = document(&ir, Encoding::Json, None).unwrap();
    assert!(!imported);
    let losses = without_assumed_joints(losses);
    assert!(losses.is_empty(), "{losses:?}");
    let plane = &feature(&output, "Plane")["plane"];
    assert_eq!(plane["type"], "offset");
    assert_eq!(plane["distance"], "off");
    assert_eq!(plane["base"]["type"], "face");
    assert!(plane["base"].get("centred").is_none());
    assert_eq!(plane["base"]["name"], "F2:top");
    assert_eq!(
        plane["base"]["anchor"]["target"]["certificate"]["kind"],
        "lineage"
    );
    assert_eq!(feature(&output, "Sketch2")["plane"]["type"], "construction");
    assert_eq!(feature(&output, "Sketch2")["plane"]["feature"], 3);
    output
}

fn body_named<'a>(report: &'a Value, name: &str) -> &'a Value {
    report["bodies"]
        .as_array()
        .unwrap()
        .iter()
        .find(|body| body["name"] == name)
        .unwrap_or_else(|| panic!("missing {name} in {report}"))
}

fn expect_boss(report: &Value, z0: f64, z1: f64, base_height: f64) {
    let base = body_named(report, "Body1");
    let boss = body_named(report, "Body2");
    close(base["volume_mm3"].as_f64().unwrap(), base_height * 100.0);
    close(base["bbox"]["max"][2].as_f64().unwrap(), base_height);
    close(boss["volume_mm3"].as_f64().unwrap(), 8.0);
    close(boss["bbox"]["min"][0].as_f64().unwrap(), 2.0);
    close(boss["bbox"]["min"][1].as_f64().unwrap(), 3.0);
    close(boss["bbox"]["min"][2].as_f64().unwrap(), z0);
    close(boss["bbox"]["max"][0].as_f64().unwrap(), 4.0);
    close(boss["bbox"]["max"][1].as_f64().unwrap(), 5.0);
    close(boss["bbox"]["max"][2].as_f64().unwrap(), z1);
}

#[test]
fn a_face_offset_datum_follows_the_face_and_the_offset() {
    let output = face_offset_plate();
    let Some(report) = eval_cli("face-offset", &output) else {
        return;
    };
    expect_boss(&report, 14.0, 16.0, 10.0);
    let Some(taller) = eval_cli("face-offset-h", &with_expr(&output, "h", "16 mm")) else {
        return;
    };
    expect_boss(&taller, 20.0, 22.0, 16.0);
    let Some(farther) = eval_cli("face-offset-d", &with_expr(&output, "off", "8 mm")) else {
        return;
    };
    expect_boss(&farther, 18.0, 20.0, 10.0);
}

#[test]
fn a_coincident_face_datum_stays_refused() {
    let mut ir = design::cube();
    design::push_sketch(
        &mut ir,
        "Sketch1",
        design::frame(UnitVector3::Z_AXIS),
        design::polygon(&[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]]),
    );
    design::push_extrusion(&mut ir, "Extrude1", "Sketch1", Boolean::NewBody, 10.0);
    push_plane(
        &mut ir,
        construction(
            vec![plane_input(
                Relation::Coincident,
                PickTarget::Entity(TopoName::Generated {
                    kind: NameKind::Face,
                    feature: design::feature_id("Extrude1"),
                    role: Some(GenerationRole::End),
                    generator: None,
                    index: None,
                }),
                None,
                None,
            )],
            Some(plane_value(
                [0.0, 0.0, 10.0],
                UnitVector3::Z_AXIS,
                UnitVector3::X_AXIS,
            )),
        ),
    );
    let message = refusal(document(&ir, Encoding::Json, None));
    assert!(
        message.contains("does not reference a principal or datum plane"),
        "{message}"
    );
}

#[test]
fn stored_feature_refuses_stale_current_rolled_back_tail_and_multi_region_body() {
    use cadmpeg_ir::design::container::{Container, Rollback};

    let mut rolled_back = design::cube();
    let body = rolled_back.geometry.bodies[0].id.clone();
    design::push_feature(&mut rolled_back, "Base", stored(vec![body.clone()]));
    design::push_sketch(
        &mut rolled_back,
        "Sketch",
        design::frame(UnitVector3::Z_AXIS),
        design::polygon(&[[0.0, 0.0], [5.0, 0.0], [5.0, 5.0], [0.0, 5.0]]),
    );
    let root = rolled_back.design.scopes[0].roots[0].clone();
    let Container::Ordered { rollback, .. } = rolled_back
        .design
        .containers
        .iter_mut()
        .find(|container| container.id() == &root)
        .unwrap()
    else {
        panic!("ordered root");
    };
    *rollback = Some(Rollback::Before(Member::Feature(design::feature_id(
        "Sketch",
    ))));
    assert!(matches!(
        document(&rolled_back, Encoding::Json, Some(exporter())),
        Err(CodecError::NotImplemented(_))
    ));

    let mut multi_region = design::cube();
    let body = multi_region.geometry.bodies[0].id.clone();
    let mut extra_region = multi_region.geometry.regions[0].clone();
    extra_region.id = "synthetic:test:region#extra".try_into().unwrap();
    multi_region.geometry.regions.push(extra_region);
    let err = crate::writer::stored::selected_bodies_for_test(&multi_region.geometry, &[body])
        .unwrap_err()
        .to_string();
    assert!(err.contains("exactly one region"), "{err}");

    let mut stale = design::cube();
    let body = stale.geometry.bodies[0].id.clone();
    design::push_feature(&mut stale, "Base", stored(vec![body.clone()]));
    stale.design.scopes[0].current.clear();
    stale.design.scopes[0]
        .current
        .push(cadmpeg_ir::design::evaluation::CurrentState {
            bodies: vec![body],
            ..cadmpeg_ir::design::evaluation::CurrentState::new(
                Position::After(Member::Feature(design::feature_id("Base"))),
                EvaluationStatus::Stale,
            )
        });
    assert!(matches!(
        document(&stale, Encoding::Json, Some(exporter())),
        Err(CodecError::NotImplemented(_))
    ));
}

#[test]
fn the_features_of_a_placed_container_are_frozen() {
    use cadmpeg_ir::design::container::Container;

    let mut ir = design::cube();
    design::push_sketch(
        &mut ir,
        "Sketch",
        design::frame(UnitVector3::Z_AXIS),
        design::polygon(&[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]]),
    );
    design::push_extrusion(&mut ir, "Extrude", "Sketch", Boolean::NewBody, 10.0);
    let (live, _, imported, _, _) = document(&ir, Encoding::Json, Some(exporter())).unwrap();
    assert!(!imported);
    assert_eq!(live["features"].as_array().unwrap().len(), 2);

    let Container::Ordered { placement, .. } = &mut ir.design.containers[0] else {
        panic!("ordered root");
    };
    let mut moved = design::frame(UnitVector3::Z_AXIS);
    moved.origin =
        cadmpeg_ir::scalar::FinitePoint3::new(cadmpeg_ir::math::Point3::new(5.0, 0.0, 0.0))
            .unwrap();
    *placement = Some(Box::new(
        cadmpeg_ir::design::construction::Construction::new(Vec::new(), Some(moved)),
    ));
    let (frozen, _, imported, _, losses) = document(&ir, Encoding::Json, Some(exporter())).unwrap();
    assert!(imported);
    let features = frozen["features"].as_array().unwrap();
    assert_eq!(features.len(), 1);
    assert_eq!(features[0]["name"], "Import1");
    assert!(losses.iter().any(|loss| {
        loss.code == crate::loss::SolidcraftLossCode::WriterHistoryStepFallback.kind()
            && loss.message.contains("no placement for the container")
    }));
}

#[test]
fn face_offset_datum_in_non_root_component_is_refused() {
    let mut ir = design::cube();
    let child_id: cadmpeg_ir::ids::ProductDefinitionId = "synthetic:test:product-definition#child"
        .try_into()
        .unwrap();
    let mut child = ir.model.product_definitions[0].clone();
    child.id = child_id.clone();
    child.bodies.clear();
    child.occurrences.clear();
    ir.model.product_definitions.push(child);
    design::push_sketch(
        &mut ir,
        "Sketch1",
        design::frame(UnitVector3::Z_AXIS),
        design::polygon(&[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]]),
    );
    design::push_extrusion(&mut ir, "Extrude1", "Sketch1", Boolean::NewBody, 10.0);
    let offset = design::push_length(&mut ir, "Extrude1", "off", 4.0);
    let mut input = plane_input(
        Relation::Offset,
        PickTarget::Entity(TopoName::Generated {
            kind: NameKind::Face,
            feature: design::feature_id("Extrude1"),
            role: Some(GenerationRole::End),
            generator: None,
            index: None,
        }),
        Some(ScalarDimension::Length(offset)),
        None,
    );
    let Some(InputReference::Picks(selection)) = &mut input.reference else {
        panic!("pick");
    };
    let Picks::Named(picks) = &mut selection.picks else {
        panic!("picks");
    };
    let mut picks = picks.clone().into_vec();
    picks[0].witness = Some(witness_at([1.0, 2.0, 10.0]));
    selection.picks = Picks::Named(Members::new(picks).unwrap());
    push_plane(
        &mut ir,
        construction(
            vec![input],
            Some(plane_value(
                [1.0, 2.0, 14.0],
                UnitVector3::Z_AXIS,
                UnitVector3::X_AXIS,
            )),
        ),
    );
    ir.design.features.last_mut().unwrap().component = Some(child_id);
    let message = refusal(document(&ir, Encoding::Json, None));
    assert!(message.contains("non-root component"), "{message}");
}

#[test]
fn stored_subset_retains_transitive_procedural_surface_support() {
    use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
    use cadmpeg_ir::geometry::{ProceduralSurface, SurfaceGeometry};

    let mut ir = design::cube();
    let mut detached_support = ir.geometry.surfaces[0].clone();
    detached_support.id = "synthetic:test:surface#support".try_into().unwrap();
    ir.geometry.surfaces.push(detached_support.clone());
    let proc_id: cadmpeg_ir::ids::ProceduralSurfaceId = "synthetic:test:procedural-surface#replica"
        .try_into()
        .unwrap();
    let cache = ir.geometry.surfaces[0].geometry.solved().cloned();
    ir.geometry.surfaces[0].geometry = SurfaceGeometry::Procedural {
        construction: proc_id.clone(),
        cache,
    };
    ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
        proc_id,
        ProceduralSurfaceDefinition::Replica {
            source: detached_support.id.clone(),
            transform: cadmpeg_ir::transform::Transform::identity(),
        },
        None,
    ));
    let body = ir.geometry.bodies[0].id.clone();
    let subset = crate::writer::stored::selected_bodies_for_test(&ir.geometry, &[body]).unwrap();
    assert!(
        subset
            .surfaces
            .iter()
            .any(|surface| surface.id == detached_support.id),
        "support surface should be retained transitively"
    );
    assert_eq!(subset.procedural_surfaces.len(), 1);
}
