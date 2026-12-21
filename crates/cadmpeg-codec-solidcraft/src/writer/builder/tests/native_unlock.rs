// SPDX-License-Identifier: Apache-2.0
//! Live checks for the native-unlock writer paths.
//!
//! Pure assertions run without `solidcraft-cli`. Evaluation runs when the
//! binary is present, and fails when `SOLIDCRAFT_CLI` names a missing file.

use super::*;
use cadmpeg_ir::design::ops::sketch::{
    DefiningRole, EntityRole, Operand, PlanarCurve, SketchRelation,
};
use cadmpeg_ir::design::options::SymmetricMeasure;
use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::report::Severity;

fn volume(report: &Value) -> f64 {
    report["bodies"]
        .as_array()
        .expect("bodies")
        .iter()
        .map(|body| body["volume_mm3"].as_f64().unwrap())
        .sum()
}

fn close(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() < 0.05,
        "actual {actual} expected {expected}"
    );
}

fn thickness(report: &Value) -> f64 {
    let bbox = &report["bodies"][0]["bbox"];
    let min = bbox["min"][2].as_f64().unwrap();
    let max = bbox["max"][2].as_f64().unwrap();
    max - min
}

fn rectangle(depth: f64) -> CadIr {
    let mut ir = design::cube();
    design::push_sketch(
        &mut ir,
        "Sketch",
        design::frame(UnitVector3::Z_AXIS),
        design::polygon(&[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]]),
    );
    design::push_extrusion(&mut ir, "Extrude", "Sketch", Boolean::NewBody, depth);
    ir
}

fn symmetric_plate(depth: f64, measure: SymmetricMeasure) -> CadIr {
    let mut ir = rectangle(depth);
    let distance = design::push_length(&mut ir, "Extrude", "depth", depth);
    let extrude = design::extrude(&mut ir, "Extrude");
    extrude.span = Some(Span::Symmetric {
        amount: Some(distance),
        measure: Some(measure),
        limit: None,
    });
    ir
}

fn with_expr(document: &Value, name: &str, expr: &str) -> Value {
    let mut document = document.clone();
    let parameter = document["params"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|parameter| parameter["name"] == name)
        .unwrap();
    parameter["expr"] = json!(expr);
    document
}

#[test]
fn symmetric_measures_write_both_conventions_and_edit() {
    for (measure, convention, at_four, at_six) in [
        (SymmetricMeasure::PerSide, "legacy_per_side", 800.0, 1200.0),
        (SymmetricMeasure::Total, "total_distance", 400.0, 600.0),
    ] {
        let (output, _, imported, _, losses) =
            document(&symmetric_plate(4.0, measure), Encoding::Json, None).unwrap();
        assert!(!imported);
        assert!(losses.is_empty(), "{losses:?}");
        let extent = &output["features"][1]["extent"];
        assert_eq!(extent["direction"], "symmetric");
        assert_eq!(extent["convention"], convention);
        assert_eq!(extent["distance"], "depth");
        let Some(report) = eval_cli(convention, &output) else {
            continue;
        };
        assert_eq!(report["bodies"].as_array().unwrap().len(), 1);
        close(volume(&report), at_four);
        close(thickness(&report), at_four / 100.0);
        let Some(edited) = eval_cli(
            &format!("{convention}-edited"),
            &with_expr(&output, "depth", "6 mm"),
        ) else {
            continue;
        };
        close(volume(&edited), at_six);
        close(thickness(&edited), at_six / 100.0);
    }
}

#[test]
fn unstated_symmetric_measure_requires_evaluation_proof() {
    use cadmpeg_ir::design::evaluation::{
        Evaluation, EvaluationStatus, StateBase, StateContent, StateDelta,
    };
    use cadmpeg_ir::design::refs::{Evaluated, Member, Position};
    use cadmpeg_ir::document::Topology;
    use cadmpeg_ir::geometry::analytic::PlaneSurface;
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, Surface, SurfaceGeometry};
    use cadmpeg_ir::ids::{BodyId, FaceId, RegionId, ShellId, SurfaceId};
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::topology::{Body, BodyKind, Face, FaceLoops, Region, Sense, Shell};

    let mut unstated = symmetric_plate(4.0, SymmetricMeasure::Total);
    {
        let extrude = design::extrude(&mut unstated, "Extrude");
        if let Some(Span::Symmetric { measure, .. }) = &mut extrude.span {
            *measure = None;
        }
    }
    // Without input/after evaluations establishing the convention, the writer
    // does not invent a convention from the format or operation kind.
    let err = document(&unstated, Encoding::Json, None).unwrap_err();
    assert!(err.to_string().contains("unsupported span"), "{err}");

    // Add unambiguous input and after evaluations with caps at ±2.0 (Total for amount=4.0).
    let scope_def = unstated.design.scopes[0].definition.clone();
    let container_id = unstated.design.scopes[0].roots[0].clone();
    let feat_id = unstated
        .design
        .features
        .iter()
        .find(|f| f.name.as_deref() == Some("Extrude"))
        .unwrap()
        .id
        .clone();
    let mut after_topo = Topology::default();
    let b_id = BodyId::mint("test:solidcraft:body#1").unwrap();
    let r_id = RegionId::mint("test:solidcraft:region#1").unwrap();
    let s_id = ShellId::mint("test:solidcraft:shell#1").unwrap();
    after_topo.bodies.push(Body {
        id: b_id.clone(),
        kind: BodyKind::Solid,
        transform: None,
        name: None,
        color: None,
        visible: None,
        unstated: None,
    });
    after_topo
        .regions
        .push(Region::new(r_id.clone(), b_id, vec![s_id.clone()]));
    after_topo.shells.push(Shell::new(s_id.clone(), r_id));
    for (idx, z) in [(1, -2.0), (2, 2.0)] {
        let surf_id = SurfaceId::mint(format!("test:solidcraft:surf#{idx}")).unwrap();
        let fc_id = FaceId::mint(format!("test:solidcraft:face#{idx}")).unwrap();
        after_topo.surfaces.push(Surface {
            id: surf_id.clone(),
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                PlaneSurface::try_new(
                    Point3::new(0.0, 0.0, z),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                )
                .unwrap(),
            )),
            source_object: None,
        });
        after_topo.faces.push(Face {
            non_boundary_wires: Vec::new(),
            id: fc_id,
            shell: s_id.clone(),
            surface: surf_id,
            sense: Sense::Forward,
            loops: FaceLoops::unspecified(Vec::new()),
            name: None,
            color: None,
            tolerance: None,
        });
    }
    unstated.design.evaluations = vec![
        Evaluation {
            id: cadmpeg_ir::design::ids::EvaluationId::mint("test:solidcraft:eval#start").unwrap(),
            scope: scope_def.clone(),
            configuration: None,
            of: Evaluated::State(Position::Start(container_id)),
            status: EvaluationStatus::Current,
            content: Some(StateContent {
                base: StateBase::Empty,
                delta: StateDelta::default(),
            }),
            native_ref: None,
        },
        Evaluation {
            id: cadmpeg_ir::design::ids::EvaluationId::mint("test:solidcraft:eval#after").unwrap(),
            scope: scope_def,
            configuration: None,
            of: Evaluated::State(Position::After(Member::Feature(feat_id))),
            status: EvaluationStatus::Current,
            content: Some(StateContent {
                base: StateBase::Empty,
                delta: StateDelta {
                    records: after_topo,
                    ..StateDelta::default()
                },
            }),
            native_ref: None,
        },
    ];
    let (output, _, imported_resolved, _, losses_resolved) =
        document(&unstated, Encoding::Json, None).unwrap();
    assert!(!imported_resolved);
    assert!(losses_resolved.is_empty(), "{losses_resolved:?}");
    let extent = &output["features"][1]["extent"];
    assert_eq!(extent["direction"], "symmetric");
    assert_eq!(extent["convention"], "total_distance");
}

#[test]
fn a_canvas_is_omitted_without_a_step_import() {
    let mut ir = rectangle(10.0);
    design::push_feature(
        &mut ir,
        "Canvas",
        FeatureOperation::Native {
            kind: cadmpeg_ir::codec_name!("f3d:Canvas"),
            marker: Some(cadmpeg_ir::design::feature::TimelineMarker::ReferenceImage),
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
        },
    );
    // Canvas sits between the sketch and the extrude in the timeline.
    let canvas = ir.design.features.pop().unwrap();
    let extrude = ir.design.features.pop().unwrap();
    ir.design.features.push(canvas);
    ir.design.features.push(extrude);
    let members = design::members(&mut ir);
    let canvas_member = members.pop().unwrap();
    let extrude_member = members.pop().unwrap();
    members.push(canvas_member);
    members.push(extrude_member);

    let (output, _, imported, _, losses) = document(&ir, Encoding::Json, None).unwrap();
    assert!(!imported);
    assert_native(&output, 2);
    let features = output["features"].as_array().unwrap();
    assert_eq!(features[0]["type"], "sketch");
    assert_eq!(features[0]["id"], json!(1));
    assert_eq!(features[1]["type"], "extrude");
    assert_eq!(features[1]["id"], json!(3));
    assert_eq!(features[1]["sketch"], json!(1));
    assert!(losses.iter().any(|loss| {
        loss.code == crate::loss::SolidcraftLossCode::WriterPresentationFeatureOmitted.kind()
            && loss.severity == Severity::Info
            && loss.message.contains("f3d:Canvas")
    }));
    if let Some(report) = eval_cli("canvas", &output) {
        assert_eq!(report["bodies"].as_array().unwrap().len(), 1);
        close(volume(&report), 1000.0);
    }
}

#[test]
fn an_arc_point_role_and_a_spline_evaluate() {
    use cadmpeg_test_support::design as support;

    let mut ir = rectangle(5.0);
    support::push_sketch(
        &mut ir,
        "Arc",
        support::frame(UnitVector3::Z_AXIS),
        vec![support::arc(
            [0.0, 0.0],
            10.0,
            0.0,
            std::f64::consts::FRAC_PI_2,
        )],
    );
    let mut start = support::entity(
        &support::sketch_id("Arc"),
        "start",
        PlanarCurve::Point(support::point(10.0 + 2.5e-8, 0.0)),
    );
    start.roles.push(EntityRole {
        of: support::entity_id("Arc-0"),
        role: DefiningRole::Start,
    });
    ir.design.sketch_entities.push(start);

    let spline = PcurveNurbs::from_lanes(
        2,
        vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        vec![
            Point2 { u: 0.0, v: 0.0 },
            Point2 { u: 1.0, v: 1.0 },
            Point2 { u: 2.0, v: 0.0 },
        ],
        None,
        false,
    )
    .unwrap();
    support::push_sketch(
        &mut ir,
        "Spline",
        support::frame(UnitVector3::Z_AXIS),
        vec![PlanarCurve::Nurbs(spline)],
    );
    for (key, at, role) in [
        ("spline-start", [0.0, 0.0], DefiningRole::Start),
        ("spline-end", [2.0, 0.0], DefiningRole::End),
    ] {
        let mut point = support::entity(
            &support::sketch_id("Spline"),
            key,
            PlanarCurve::Point(support::point(at[0], at[1])),
        );
        point.roles.push(EntityRole {
            of: support::entity_id("Spline-0"),
            role,
        });
        ir.design.sketch_entities.push(point);
    }

    let (output, _, imported, _, _) = document(&ir, Encoding::Json, None).unwrap();
    assert!(!imported);
    let spline = output["features"]
        .as_array()
        .unwrap()
        .iter()
        .find(|feature| feature["name"] == "Spline")
        .unwrap();
    let curve = &spline["sketch"]["curves"][0];
    assert!(curve.get("a").is_none());
    assert!(curve.get("b").is_none());
    assert_eq!(curve["pts"], json!([1, 2, 3]));
    if let Some(report) = eval_cli("arc-spline", &output) {
        assert_eq!(report["bodies"].as_array().unwrap().len(), 1);
        close(volume(&report), 500.0);
    }
}

#[test]
fn a_multi_entity_coincident_sketch_solves() {
    let mut ir = rectangle(4.0);
    let point = |key: &str| Operand::Entity(design::entity_id(key));
    for (index, at) in [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]].into_iter().enumerate() {
        ir.design.sketch_entities.push(design::entity(
            &design::sketch_id("Sketch"),
            &format!("corner{index}"),
            PlanarCurve::Point(design::point(at[0], at[1])),
        ));
    }
    for (name, other) in [("corners", "corner1"), ("on_line", "Sketch-0")] {
        design::push_constraint(
            &mut ir,
            "Sketch",
            name,
            SketchRelation::Coincident {
                a: point("corner0"),
                b: point(other),
            },
        );
    }
    let (output, _, imported, _, losses) = document(&ir, Encoding::Json, None).unwrap();
    assert!(!imported, "{losses:?}");
    let constraints = output["features"][0]["sketch"]["constraints"]
        .as_array()
        .unwrap();
    assert!(constraints.iter().any(|item| item["type"] == "coincident"));
    assert!(constraints
        .iter()
        .any(|item| item["type"] == "point_on_curve"));
    if let Some(report) = eval_cli("coincident", &output) {
        assert_eq!(report["bodies"].as_array().unwrap().len(), 1);
        close(volume(&report), 400.0);
    }
}

fn canvas_operation() -> FeatureOperation {
    FeatureOperation::Native {
        kind: cadmpeg_ir::codec_name!("f3d:Canvas"),
        marker: Some(cadmpeg_ir::design::feature::TimelineMarker::ReferenceImage),
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }
}

fn push_text_parameter(ir: &mut CadIr, id: &str, name: &str) {
    use cadmpeg_ir::design::parameter::{DesignParameter, ParameterDefinition, ParameterValue};
    use cadmpeg_ir::design::units::ValueKind;

    let scope = ir.design.scopes.first().map_or_else(
        || ir.model.product_definitions[0].id.clone(),
        |scope| scope.definition.clone(),
    );
    ir.design.parameters.push(DesignParameter {
        id: id.try_into().unwrap(),
        scope,
        owner: None,
        position: None,
        name: cadmpeg_core::text::NonBlankString::new(name),
        kind: Some(ValueKind::Text),
        unit: None,
        definition: ParameterDefinition::Driven,
        value: Some(ParameterValue::Text("sketch text".into())),
        display: None,
        tolerance: None,
        decimals: None,
        comment: None,
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
        native_ref: None,
    });
}

#[test]
fn rollback_marker_excludes_omitted_canvas() {
    use cadmpeg_ir::design::container::{Container, Rollback};

    let mut ir = rectangle(10.0);
    design::push_feature(&mut ir, "Canvas", canvas_operation());
    design::push_sketch(
        &mut ir,
        "SecondSketch",
        design::frame(UnitVector3::Z_AXIS),
        design::polygon(&[[20.0, 0.0], [30.0, 0.0], [30.0, 10.0], [20.0, 10.0]]),
    );
    design::push_extrusion(
        &mut ir,
        "SecondExtrude",
        "SecondSketch",
        Boolean::NewBody,
        10.0,
    );
    let root = ir.design.scopes[0].roots[0].clone();
    let Container::Ordered { rollback, .. } = ir
        .design
        .containers
        .iter_mut()
        .find(|container| container.id() == &root)
        .unwrap()
    else {
        panic!("ordered root container");
    };
    *rollback = Some(Rollback::Before(Member::Feature(design::feature_id(
        "SecondSketch",
    ))));

    let (output, _, imported, _, _) = document(&ir, Encoding::Json, None).unwrap();
    assert!(!imported);
    assert_eq!(output["features"].as_array().unwrap().len(), 4);
    assert_eq!(output["marker"], json!(2));

    if let Some(cli) = solidcraft_cli_path() {
        let path = std::env::temp_dir().join(format!(
            "solidcraft-canvas-marker-{}.sc",
            std::process::id()
        ));
        let report = std::env::temp_dir().join(format!(
            "solidcraft-canvas-marker-{}.json",
            std::process::id()
        ));
        std::fs::write(&path, serde_json::to_vec(&output).unwrap()).unwrap();
        let status = std::process::Command::new(cli)
            .args([
                "eval",
                &path.to_string_lossy(),
                "--json-out",
                &report.to_string_lossy(),
            ])
            .output()
            .unwrap();
        assert!(
            status.status.success(),
            "canvas-marker eval failed {}\n{}",
            status.status,
            String::from_utf8_lossy(&status.stderr)
        );
        let parsed: Value =
            cadmpeg_core::serde_erase::json::from_slice(&std::fs::read(&report).unwrap()).unwrap();
        assert_eq!(parsed["bodies"].as_array().unwrap().len(), 1);
        close(volume(&parsed), 1000.0);
        assert_eq!(parsed["timeline"][2]["rolled_back"], true);
        assert_eq!(parsed["timeline"][3]["rolled_back"], true);
        std::fs::remove_file(path).unwrap();
        std::fs::remove_file(report).unwrap();
    }
}

#[test]
fn pattern_targeting_omitted_canvas_is_refused() {
    use cadmpeg_ir::design::ops::body::PatternSeeds;

    let mut ir = rectangle(10.0);
    design::push_feature(&mut ir, "Canvas", canvas_operation());
    let mut operation = rectangular("Canvas", Dimension::Literal(2), 20.0);
    if let FeatureOperation::Pattern(pattern) = &mut operation {
        if let PatternSeeds::Features { method, .. } = &mut pattern.seeds {
            *method = None;
        }
    }
    design::push_feature(&mut ir, "PatternCanvas", operation);

    let err = document(&ir, Encoding::Json, None).unwrap_err();
    assert!(
        matches!(err, CodecError::NotImplemented(_)),
        "unexpected error: {err:?}"
    );
}

#[test]
fn text_parameter_loss_survives_empty_history_and_step_fallback() {
    let mut empty_history = design::cube();
    push_text_parameter(&mut empty_history, "test:empty:parameter#text", "label");
    let (_, _, imported, _, losses) = document(
        &empty_history,
        Encoding::Json,
        Some(crate::writer::import::test_step_exporter),
    )
    .unwrap();
    assert!(imported);
    assert!(
        losses.iter().any(|loss| {
            loss.code == crate::loss::SolidcraftLossCode::WriterTextParameterOmitted.kind()
                && loss.message.contains("test:empty:parameter#text")
        }),
        "{losses:?}"
    );

    let mut fallback = crate::integration_tests::sketch_writer::dependency_cut_ir();
    push_text_parameter(&mut fallback, "test:fallback:parameter#text", "label");
    let (_, _, imported, _, losses) = document(
        &fallback,
        Encoding::Json,
        Some(crate::writer::import::test_step_exporter),
    )
    .unwrap();
    assert!(imported);
    assert!(
        losses.iter().any(|loss| {
            loss.code == crate::loss::SolidcraftLossCode::WriterTextParameterOmitted.kind()
                && loss.message.contains("test:fallback:parameter#text")
        }),
        "{losses:?}"
    );
}

#[test]
fn post_cut_canvas_keeps_feature_outcomes_counts_exact() {
    use cadmpeg_ir::codec::write::{Consumption, EncodeInput};

    let mut ir = crate::integration_tests::sketch_writer::dependency_cut_ir();
    design::push_feature(&mut ir, "Canvas", canvas_operation());

    let body = write(
        EncodeInput::new(&ir, None),
        Encoding::Json,
        Consumption::NotConsumed,
        Some(crate::writer::import::test_step_exporter),
    )
    .unwrap();
    assert!(
        body.notes
            .iter()
            .any(|note| note == "feature outcomes: 2 live native, 1 frozen import (1 subsumed)"),
        "{:?}",
        body.notes
    );
}

#[test]
fn weldment_and_body_export_markers_are_omitted_with_a_loss() {
    use cadmpeg_ir::design::feature::TimelineMarker;

    for (marker, kind) in [
        (
            TimelineMarker::Weldment,
            cadmpeg_ir::codec_name!("sldprt:Weldment"),
        ),
        (
            TimelineMarker::BodyExport,
            cadmpeg_ir::codec_name!("sldprt:Save Bodies"),
        ),
    ] {
        let mut ir = rectangle(10.0);
        design::push_feature(
            &mut ir,
            "Marker",
            FeatureOperation::Native {
                kind: kind.clone(),
                marker: Some(marker),
                native_options: NativeOptions::new(),
                source_settings: NativeOptions::new(),
            },
        );
        let (output, _, imported, _, losses) = document(&ir, Encoding::Json, None).unwrap();
        assert!(!imported, "{marker:?}");
        assert_native(&output, 2);
        assert!(
            losses.iter().any(|loss| {
                loss.code == crate::loss::SolidcraftLossCode::WriterProductMarkerOmitted.kind()
                    && loss.severity == Severity::Info
                    && loss.message.contains(kind.as_str())
            }),
            "{marker:?}"
        );
    }
}
