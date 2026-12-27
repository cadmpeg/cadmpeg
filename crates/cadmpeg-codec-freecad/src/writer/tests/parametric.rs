// SPDX-License-Identifier: Apache-2.0

use std::fs;
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::process::Command;

use cadmpeg_core::decode::DecodeDepth;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue, SourceAttribute};
use cadmpeg_ir::codec::write::{ArenaCoverage, ArenaDisposition, EncodeInput, Encoder};
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::design::construction::{ConstructionInput, InputReference, SourceMode};
use cadmpeg_ir::design::container::{Container, Rollback};
use cadmpeg_ir::design::dimension::{Dimension, ParameterRef, RefTarget};
use cadmpeg_ir::design::edit::{evaluate, Value};
use cadmpeg_ir::design::evaluation::{
    CurrentState, Evaluation, EvaluationStatus, StateBase, StateContent, StateDelta,
};
use cadmpeg_ir::design::expr::{
    self, Expression, ExpressionDialect, ExpressionToken, Neutral, Node as ExprNode, UnaryOp,
};
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::{FeatureId, ParameterId, SpreadsheetId};
use cadmpeg_ir::design::names::{CodecName, NativeNameValue};
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::ops::sketch::{
    DistanceAxis, EntityDefinition, Operand, Planar, PlanarCurve, RadialMeasure, SketchLoop,
    SketchPlane, SketchRelation,
};
use cadmpeg_ir::design::ops::swept::{ExtrudeDirection, ExtrudeDraft};
use cadmpeg_ir::design::options::{
    BodyForm, Boolean, BooleanOp, LoopNesting, NativeOption, Targets,
};
use cadmpeg_ir::design::parameter::{
    DesignParameter, DimensionDisplay, ParameterDefinition, ParameterOwner, ParameterValue,
    Tolerance,
};
use cadmpeg_ir::design::refs::{Evaluated, Member, Position};
use cadmpeg_ir::design::selection::{
    Anchor, BoundaryUse, Fragment, PickTarget, Picks, PrincipalEntity, Selection, SketchRegion,
    Unordered,
};
use cadmpeg_ir::design::spreadsheet::{CellAddress, Spreadsheet, SpreadsheetCell};
use cadmpeg_ir::design::units::{Quantity, Unit, UnitSymbol, ValueKind};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::native::Native;
use cadmpeg_ir::report::export::{ExportReport, FeatureOperationKind, LoweringOutcome};
use cadmpeg_ir::scalar::Length;
use cadmpeg_ir::topology::{CoedgeUseCurve, ParameterInterval};
use cadmpeg_ir::units::{FinitePoint3, UnitVector2, UnitVector3};
use cadmpeg_test_support::assembly::two_cubes;
use cadmpeg_test_support::design;
use roxmltree::Node;
use zip::ZipArchive;

use super::live::{freecad_cli_path, output_directory, run_script};
use crate::test_support::with_service_context;
use crate::FcstdCodec;

const SUCCESS_MARKER: &str = "CADMPEG_FREECAD_PARAMETRIC_OK";

fn set_parameter_sheet(ir: &mut cadmpeg_ir::CadIr) -> Dimension<Length> {
    set_parameter_sheet_of(ir, 10.0)
}

fn set_parameter_sheet_of(ir: &mut cadmpeg_ir::CadIr, millimetres: f64) -> Dimension<Length> {
    let height = design::push_length::<Length>(ir, "Parameters", "Height", millimetres);
    let Dimension::Parameter(parameter_id) = &height else {
        panic!("a test parameter has an identity")
    };
    let sheet =
        SpreadsheetId::mint("synthetic:test:spreadsheet#parameters").expect("spreadsheet id");

    let record = Spreadsheet::new(
        sheet.clone(),
        vec![SpreadsheetCell {
            address: CellAddress::parse("A1").expect("cell address"),
            parameter: parameter_id.clone(),
        }],
        Vec::new(),
        Vec::new(),
        Vec::new(),
        None,
    )
    .expect("spreadsheet record");
    ir.design.spreadsheets.push(record);
    design::push_feature(ir, "Parameters", FeatureOperation::Spreadsheet(sheet));

    height
}

fn frame_at_z(z: f64) -> cadmpeg_ir::design::construction::FrameValue {
    let mut frame = design::frame(UnitVector3::Z_AXIS);
    frame.origin = FinitePoint3::new(Point3::new(0.0, 0.0, z)).expect("frame origin");
    frame
}

fn add_rectangle(ir: &mut cadmpeg_ir::CadIr, name: &str, origin_x: f64, width: f64, height: f64) {
    design::push_sketch(
        ir,
        name,
        frame_at_z(0.0),
        design::polygon(&[
            [origin_x, 0.0],
            [origin_x + width, 0.0],
            [origin_x + width, height],
            [origin_x, height],
        ]),
    );
    let mut construction = design::entity(
        &design::sketch_id(name),
        &format!("{name}-4"),
        design::line([origin_x, 0.0], [origin_x + width, height]),
    );
    construction.construction = Some(true);
    ir.design.sketch_entities.push(construction);
    for (index, relation) in [
        SketchRelation::Horizontal {
            a: Operand::Entity(design::entity_id(&format!("{name}-0"))),
            b: None,
        },
        SketchRelation::Vertical {
            a: Operand::Entity(design::entity_id(&format!("{name}-1"))),
            b: None,
        },
        SketchRelation::Horizontal {
            a: Operand::Entity(design::entity_id(&format!("{name}-2"))),
            b: None,
        },
        SketchRelation::Vertical {
            a: Operand::Entity(design::entity_id(&format!("{name}-3"))),
            b: None,
        },
    ]
    .into_iter()
    .enumerate()
    {
        design::push_constraint(ir, name, &format!("{name}-axis-{index}"), relation);
    }
}

fn add_pad(ir: &mut cadmpeg_ir::CadIr, name: &str, sketch: &str, depth: Dimension<Length>) {
    let mut extrude = design::extrusion(design::sketch_id(sketch), Boolean::NewBody, 10.0);
    let Some(Span::Between { end, .. }) = &mut extrude.span else {
        panic!("test pad has a blind span")
    };
    **end = Limit::Amount(depth);
    design::push_feature(ir, name, FeatureOperation::Extrude(Box::new(extrude)));
}

fn add_pocket(ir: &mut cadmpeg_ir::CadIr, target: Option<FeatureId>) {
    let mut extrude = design::extrusion(
        design::sketch_id("Sketch001"),
        Boolean::Apply {
            op: BooleanOp::Cut,
            targets: target.map(|feature| {
                Targets::Selected(design::picked::<Unordered>(PickTarget::FeatureResult(
                    feature,
                )))
            }),
        },
        5.0,
    );
    if let Some(ExtrudeDirection::ProfileNormal { reversed }) = &mut extrude.direction {
        *reversed = Some(Dimension::Literal(true));
    }
    extrude.output.body = Some(BodyForm::Solid);
    design::push_feature(ir, "Pocket", FeatureOperation::Extrude(Box::new(extrude)));
}

fn authored_design(with_two_bodies: bool) -> cadmpeg_ir::CadIr {
    let mut ir = design::cube();
    let height = set_parameter_sheet(&mut ir);
    add_rectangle(&mut ir, "Sketch", 0.0, 24.0, 16.0);
    add_pad(&mut ir, "Pad", "Sketch", height);
    if with_two_bodies {
        add_rectangle(&mut ir, "SketchOther", 32.0, 4.0, 4.0);
        add_pad(
            &mut ir,
            "PadOther",
            "SketchOther",
            Dimension::Literal(Length::new(4.0).unwrap()),
        );
    }

    design::push_sketch(
        &mut ir,
        "Sketch001",
        frame_at_z(10.0),
        vec![design::circle([6.0, 5.0], 2.0)],
    );
    let radius = design::push_length(&mut ir, "Sketch001", "Radius", 2.0);
    design::push_constraint(
        &mut ir,
        "Sketch001",
        "hole-radius",
        SketchRelation::Radial {
            of: design::entity_id("Sketch001-0"),
            measure: RadialMeasure::Radius,
            value: radius,
        },
    );
    add_pocket(&mut ir, Some(design::feature_id("Pad")));
    ir
}

fn encoded(ir: &cadmpeg_ir::CadIr) -> Vec<u8> {
    let mut bytes = Vec::new();
    FcstdCodec
        .plan(EncodeInput::new(ir, None))
        .expect("parametric FCStd plan")
        .write_to(&mut bytes)
        .expect("write parametric FCStd");
    bytes
}

fn xml_text(bytes: &[u8]) -> String {
    let mut archive = ZipArchive::new(Cursor::new(bytes)).expect("FCStd archive");
    let mut document = String::new();
    archive
        .by_name("Document.xml")
        .expect("Document.xml")
        .read_to_string(&mut document)
        .expect("Document.xml text");
    document
}

fn check_document_graph(bytes: &[u8]) {
    let xml = xml_text(bytes);
    let document = roxmltree::Document::parse(&xml).expect("valid Document.xml");
    let cell = document
        .descendants()
        .find(|node| node.has_tag_name("Cell"))
        .expect("parameter cell");
    assert_eq!(cell.attribute("address"), Some("A1"));
    assert_eq!(cell.attribute("alias"), Some("p_1"));
    assert_eq!(cell.attribute("content"), Some("=10 mm"));

    let expressions = document
        .descendants()
        .filter(|node| node.has_tag_name("Expression"))
        .collect::<Vec<_>>();
    assert_eq!(expressions.len(), 2);
    assert_eq!(expressions[0].attribute("path"), Some("Length"));
    assert_eq!(
        expressions[0].attribute("expression"),
        Some("Parameters.p_1")
    );
    assert_eq!(object_name(expressions[0]), Some("Pad"));

    assert_eq!(object_name(expressions[1]), Some("Sketch001"));
    assert_eq!(expressions[1].attribute("path"), Some("Constraints[0]"));
    assert_eq!(
        expressions[1].attribute("expression"),
        Some("Parameters.p_2")
    );
    let origin_features = [
        "X_Axis", "Y_Axis", "Z_Axis", "XY_Plane", "XZ_Plane", "YZ_Plane",
    ];
    assert!(!document
        .descendants()
        .any(|node| node.has_tag_name("Object") && node.attribute("type") == Some("App::Point")));
    let links = document
        .descendants()
        .find(|node| {
            object_name(*node) == Some("Origin") && node.attribute("name") == Some("OriginFeatures")
        })
        .expect("origin features")
        .descendants()
        .filter(|node| node.has_tag_name("Link"))
        .map(|node| node.attribute("value").expect("origin feature name"))
        .collect::<Vec<_>>();
    assert_eq!(links, origin_features);
    for (object, required) in [
        (
            "Body",
            &["Origin", "Sketch", "Pad", "Sketch001", "Pocket"][..],
        ),
        ("Origin", &origin_features[..]),
        ("Sketch", &["XY_Plane"][..]),
        ("Sketch001", &["XY_Plane", "Parameters"][..]),
        ("Pad", &["Sketch", "Parameters"][..]),
        ("Pocket", &["Sketch001", "Pad"][..]),
    ] {
        let dependencies = document
            .descendants()
            .find(|node| node.has_tag_name("ObjectDeps") && node.attribute("Name") == Some(object))
            .expect("dependency table");
        let names = dependencies
            .children()
            .filter_map(|node| node.attribute("Name"))
            .collect::<Vec<_>>();
        assert_eq!(names, required, "{object}");
    }

    let constraints = document
        .descendants()
        .filter(|node| node.has_tag_name("Constrain"))
        .collect::<Vec<_>>();
    assert_eq!(constraints.len(), 5);
    assert!(constraints
        .iter()
        .all(|node| node.attribute("IsDriving") == Some("1")));
    assert!(construction_geometry(&document).is_some());
}

fn object_name<'tree>(node: Node<'tree, '_>) -> Option<&'tree str> {
    node.ancestors()
        .find(|ancestor| ancestor.has_tag_name("Object"))
        .and_then(|object| object.attribute("name"))
}

fn construction_geometry<'a, 'input>(
    document: &'a roxmltree::Document<'input>,
) -> Option<Node<'a, 'input>> {
    document.descendants().find(|geometry| {
        if !geometry.has_tag_name("Geometry") || object_name(*geometry) != Some("Sketch") {
            return false;
        }
        let line = geometry
            .children()
            .find(|child| child.has_tag_name("LineSegment"));
        let construction = geometry
            .children()
            .find(|child| child.has_tag_name("Construction"));
        let extension = geometry
            .descendants()
            .find(|child| child.has_tag_name("GeoExtension"));
        let coords = line.and_then(|line| {
            Some((
                line.attribute("StartX")?.parse::<f64>().ok()?,
                line.attribute("StartY")?.parse::<f64>().ok()?,
                line.attribute("EndX")?.parse::<f64>().ok()?,
                line.attribute("EndY")?.parse::<f64>().ok()?,
            ))
        });
        coords.is_some_and(|(x1, y1, x2, y2)| {
            (x1 == 0.0) && (y1 == 0.0) && (x2 == 24.0) && (y2 == 16.0)
        }) && construction.is_some_and(|node| node.attribute("value") == Some("1"))
            && extension.is_some_and(|node| {
                node.attribute("geometryModeFlags")
                    .is_some_and(|flags| flags.ends_with("10"))
            })
    })
}

fn conflict_construction_carrier(bytes: &[u8]) -> Vec<u8> {
    let mut document = xml_text(bytes);
    let parsed = roxmltree::Document::parse(&document).expect("valid Document.xml");
    let geometry = construction_geometry(&parsed).expect("construction geometry");
    let extension = geometry
        .descendants()
        .find(|node| node.has_tag_name("GeoExtension"))
        .expect("geometry extension");
    let flags = extension
        .attribute("geometryModeFlags")
        .expect("construction mode flags");
    let replacement = flags
        .strip_suffix("10")
        .map(|prefix| format!("{prefix}00"))
        .expect("construction mode bit");
    let range = extension.range();
    let mut replacement_xml = document[range.clone()].to_owned();
    replacement_xml = replacement_xml.replace(
        &format!("geometryModeFlags=\"{flags}\""),
        &format!("geometryModeFlags=\"{replacement}\""),
    );
    document.replace_range(range, &replacement_xml);
    crate::test_support::test_archive::archive(&document)
}

fn shape_expectation(height: f64, cut_depth: f64) -> serde_json::Value {
    let box_volume = 24.0 * 16.0 * height;
    let cut_bottom = (10.0 - cut_depth).max(0.0);
    let cut_top = height.min(10.0);
    let removed_depth = (cut_top - cut_bottom).max(0.0);
    let removed_volume = std::f64::consts::PI * 4.0 * removed_depth;
    let volume = box_volume - removed_volume;
    let z_center = f64::midpoint(cut_top, cut_bottom);
    cadmpeg_core::json!({
        "solids": 1,
        "faces": 8,
        "volume": volume,
        "bounds": [0.0, 0.0, 0.0, 24.0, 16.0, height],
        "center_of_mass": [
            (12.0 * box_volume - 6.0 * removed_volume) / volume,
            (8.0 * box_volume - 5.0 * removed_volume) / volume,
            (height / 2.0 * box_volume - z_center * removed_volume) / volume
        ]
    })
}

fn route_a_expectations() -> serde_json::Value {
    let dependencies = cadmpeg_core::json!({
        "Sketch001": ["XY_Plane","Parameters"],
        "Pad": ["Sketch", "Parameters"],
        "Pocket": ["Sketch001", "Pad"]
    });
    cadmpeg_core::json!({
        "shapes": {"Body": shape_expectation(10.0, 5.0)},
        "construction": {"Sketch": [4]},
        "dependencies": dependencies.clone(),
        "edit": {
            "sheet": "Parameters",
            "alias": "p_1",
            "before": "=10 mm",
            "value": "=8 mm",
            "after": {
                "shapes": {"Body": shape_expectation(8.0, 5.0)},
                "construction": {"Sketch": [4]},
                "dependencies": dependencies
            },
            "dependent_object": "Pad",
            "dependent_property": "Length",
            "dependent_expression": "Parameters.p_1"
        }
    })
}

fn verifier_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../scripts/verify-freecad-parametric.py")
}

fn run_verifier(
    cli: &Path,
    input: &Path,
    expectations: &serde_json::Value,
) -> std::process::Output {
    let expectations_path = input.with_extension("expectations.json");
    fs::write(
        &expectations_path,
        cadmpeg_core::serde_erase::json::to_vec(expectations).expect("serialize expectations"),
    )
    .expect("write expectations");
    Command::new("python3")
        .arg(verifier_path())
        .arg("--cli")
        .arg(cli)
        .arg("--input")
        .arg(input)
        .arg("--expectations")
        .arg(expectations_path)
        .output()
        .expect("run FreeCAD parametric verifier")
}

fn assert_verifier_success(output: &std::process::Output) {
    let text = String::from_utf8_lossy(&output.stdout);
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "stdout={text}\nstderr={error}");
    assert!(
        text.contains(SUCCESS_MARKER),
        "stdout={text}\nstderr={error}"
    );
}

fn assert_verifier_failure(output: &std::process::Output, expected: &str) {
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        !output.status.success() || !text.contains(SUCCESS_MARKER),
        "{text}"
    );
    assert!(text.contains(expected), "expected {expected:?} in {text}");
}

fn check_native_redecode(bytes: &[u8]) -> cadmpeg_ir::CadIr {
    let decoded = FcstdCodec
        .decode(
            &mut Cursor::new(bytes),
            &DecodeOptions {
                demand: DecodeDepth::Design.into(),
                ..DecodeOptions::default()
            },
        )
        .expect("decode synthesized FCStd");
    let ir = decoded.into_parts().0;
    let findings = crate::test_support::validate_native(&ir);
    assert!(findings.is_empty(), "{findings:#?}");
    ir
}

#[test]
fn parametric_live_route_a_writes_redecodes_and_persists_parameter_edits() {
    let mut ir = authored_design(false);
    ir.design.features.reverse();
    let bytes = encoded(&ir);
    check_document_graph(&bytes);
    let decoded = check_native_redecode(&bytes);
    let sheet = &decoded.design.spreadsheets[0];
    let cell = &sheet.cells()[0];
    assert_eq!(sheet.cells().len(), 2);
    assert!(decoded
        .design
        .parameters
        .iter()
        .any(|p| p.id == cell.parameter && p.name.as_ref().is_some_and(|n| n.as_str() == "p_1")));
    assert_eq!(decoded.design.spreadsheets.len(), 1);
    assert_eq!(decoded.design.sketches.len(), 2);
    assert_eq!(decoded.design.sketch_constraints.len(), 5);
    assert!(decoded.design.sketch_constraints.iter().any(|c| matches!(
        c.relation,
        SketchRelation::Radial {
            value: Dimension::Parameter(_),
            ..
        }
    )));
    assert!(decoded.design.features.iter().any(|f|matches!(&f.definition.operation, FeatureOperation::Extrude(e) if matches!(e.output.boolean,Some(Boolean::Apply{op:BooleanOp::Cut,..})))));
    assert_eq!(
        decoded
            .design
            .features
            .iter()
            .filter(|feature| matches!(feature.definition.operation, FeatureOperation::Extrude(_)))
            .count(),
        2
    );
    assert!(decoded.design.sketch_entities.iter().any(|entity| {
        entity.construction == Some(true)
            && matches!(
                entity.definition,
                EntityDefinition::Free(PlanarCurve::Line { .. })
            )
    }));

    let Some(cli) = freecad_cli_path().expect("valid FreeCAD CLI selection") else {
        return;
    };
    let directory = output_directory("route-a");
    let archive = directory.join("route-a.FCStd");
    fs::write(&archive, &bytes).expect("write Route A archive");
    let conflict = directory.join("route-a-conflict.FCStd");
    fs::write(&conflict, conflict_construction_carrier(&bytes))
        .expect("write conflicting construction carrier archive");
    assert_verifier_success(&run_verifier(&cli, &archive, &route_a_expectations()));
    assert_verifier_failure(
        &run_verifier(&cli, &conflict, &route_a_expectations()),
        "geometry 4 has inconsistent construction flags, getConstruction=False",
    );
}

fn author_cache_free_extrusion(cli: &Path, archive: &Path) {
    let text = run_script(
        cli,
        archive.parent().expect("a file in a directory"),
        r#"import FreeCAD as App
import Part
import os

document = App.newDocument("RouteC")
sketch = document.addObject("Sketcher::SketchObject", "Sketch")
points = [App.Vector(x, y, 0) for x, y in ((0, 0), (20, 0), (20, 10), (0, 10))]
for index in range(4):
    sketch.addGeometry(Part.LineSegment(points[index], points[(index + 1) % 4]), False)
extrusion = document.addObject("Part::Extrusion", "Extrude")
extrusion.Base = sketch
extrusion.Solid = True
extrusion.DirMode = "Normal"
extrusion.LengthFwd = 8
document.saveAs(os.path.join(os.environ["CADMPEG_FREECAD_DIRECTORY"], "source.FCStd"))
print("CADMPEG_FREECAD_AUTHOR_OK", flush=True)
"#,
    );
    assert!(text.contains("CADMPEG_FREECAD_AUTHOR_OK"), "{text}");
}

#[test]
fn parametric_live_route_c_strips_native_records_and_rebuilds_without_cached_bodies() {
    let Some(cli) = freecad_cli_path().expect("valid FreeCAD CLI selection") else {
        return;
    };
    let directory = output_directory("route-c");
    let source = directory.join("source.FCStd");
    author_cache_free_extrusion(&cli, &source);
    let decoded = FcstdCodec
        .decode(
            &mut fs::File::open(&source).expect("open Route C source"),
            &DecodeOptions {
                demand: DecodeDepth::Design.into(),
                ..DecodeOptions::default()
            },
        )
        .expect("decode Route C source");
    let (mut ir, _, _) = decoded.into_parts();
    assert!(ir.geometry.bodies.is_empty());
    assert_eq!(ir.model.occurrences.len(), 0);
    assert_eq!(ir.model.product_definitions.len(), 1);
    assert_eq!(ir.design.features.len(), 2);
    assert!(ir.native.namespace_any("fcstd").is_some());
    ir.native = Native::default();
    ir.native
        .namespace_any_mut(cadmpeg_core::codec_id!("fcstd"));
    assert!(ir
        .native
        .namespace_any("fcstd")
        .unwrap()
        .arenas()
        .is_empty());

    let bytes = encoded(&ir);
    let redecoded = check_native_redecode(&bytes);
    assert!(redecoded.geometry.bodies.is_empty());
    assert_eq!(redecoded.design.sketches.len(), 1);
    assert!(redecoded
        .design
        .features
        .iter()
        .any(|feature| matches!(feature.definition.operation, FeatureOperation::Extrude(_))));
    let archive = directory.join("route-c.FCStd");
    fs::write(&archive, bytes).expect("write Route C archive");
    let expectations = cadmpeg_core::json!({
        "reference": {"path": source.to_string_lossy(), "object": "Extrude"},
        "shapes": {"Body": {
            "solids": 1,
            "faces": 6,
            "volume": 1600.0,
            "bounds": [0.0, 0.0, 0.0, 20.0, 10.0, 8.0],
            "center_of_mass": [10.0, 5.0, 4.0]
        }}
    });
    assert_verifier_success(&run_verifier(&cli, &archive, &expectations));
}

#[test]
fn parametric_live_synthesized_bodies_hold_their_shape() {
    let Some(cli) = freecad_cli_path().expect("valid FreeCAD CLI selection") else {
        return;
    };
    let directory = output_directory("bodies");
    for (name, ir, bodies) in [
        ("cube", design::cube(), &["Body0"][..]),
        ("assembly", two_cubes(), &["Body0", "Body1"]),
    ] {
        let archive = directory.join(format!("{name}.FCStd"));
        fs::write(&archive, encoded(&ir)).expect("write the archive");
        let shapes: serde_json::Map<_, _> = bodies
            .iter()
            .map(|body| {
                let shape = cadmpeg_core::json!({"solids": 1, "faces": 6, "volume": 1000.0});
                ((*body).to_owned(), shape)
            })
            .collect();
        let expectations = cadmpeg_core::json!({"stored": bodies, "shapes": shapes});
        assert_verifier_success(&run_verifier(&cli, &archive, &expectations));
    }
}

fn losses_of<'r>(report: &'r ExportReport, code: &str) -> Vec<&'r str> {
    cadmpeg_test_support::losses::charged_local(&report.losses, code)
}

fn parametric_plan(
    ir: &cadmpeg_ir::CadIr,
) -> Result<cadmpeg_ir::codec::write::ExportBody, cadmpeg_core::CodecError> {
    with_service_context(b"", |ctx| super::super::parametric::plan(ctx, ir))
}

fn expect_bodies_without_history(ir: &cadmpeg_ir::CadIr) {
    let refused = parametric_plan(ir).expect_err("the history has no FreeCAD form");
    assert!(
        matches!(&refused, cadmpeg_core::CodecError::NotImplemented(_)),
        "{refused}"
    );
    let plan = FcstdCodec
        .plan(EncodeInput::new(ir, None))
        .expect("the bodies are written without their history");
    let expected_code = crate::loss::FreecadLossCode::WriterHistoryOmitted
        .note("")
        .code;
    let lost: Vec<_> = plan
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == expected_code)
        .collect();
    assert_eq!(lost.len(), 1, "{lost:?}");
    if !ir.design.features.is_empty() {
        let rows = &plan
            .report()
            .lowering()
            .expect("a row per feature")
            .features;
        assert_eq!(rows.len(), ir.design.features.len());
        assert!(rows
            .iter()
            .all(|row| row.outcome == LoweringOutcome::Omitted));
    }
    let mut bytes = Vec::new();
    plan.write_to(&mut bytes).expect("write the bodies");
    let decoded = FcstdCodec
        .decode(&mut Cursor::new(&bytes), &DecodeOptions::default())
        .expect("decode the bodies");
    let written = &decoded.ir().geometry;
    assert!(!written.bodies.is_empty());
    assert_eq!(written.bodies.len(), ir.geometry.bodies.len());
    assert_eq!(written.faces.len(), ir.geometry.faces.len());
}

fn formula(text: &str, ids: &[&ParameterId]) -> ParameterDefinition {
    let refs = ids
        .iter()
        .map(|id| ParameterRef {
            target: RefTarget::Parameter((*id).clone()),
            through: None,
        })
        .collect::<Vec<_>>();
    ParameterDefinition::Expression(Expression::Neutral(Neutral(
        expr::parse(text, &refs, &[]).unwrap(),
    )))
}

#[test]
fn source_less_pad_uses_live_arithmetic_without_a_geometry_or_parameter_cache() {
    let mut ir = design::cube();
    ir.source = None;
    ir.native = Native::default();
    ir.geometry = cadmpeg_ir::document::Topology::default();
    ir.model.product_definitions[0].bodies.clear();
    add_rectangle(&mut ir, "Outline", 0.0, 8.0, 5.0);
    let depth = design::push_length(&mut ir, "Boss", "depth", 1.0);
    design::push_length::<Length>(&mut ir, "Boss", "base", 4.0);
    design::push_length::<Length>(&mut ir, "Boss", "offset", 1.0);
    let records = &mut ir.design.parameters;
    let expression = "($0 + $1) * 2 - $0 / 2";
    records[0].definition = formula(expression, &[&records[1].id, &records[2].id]);
    for record in records {
        record.value = None;
    }
    add_pad(&mut ir, "Boss", "Outline", depth);
    ir.design.features.reverse();
    let plan = FcstdCodec.plan(EncodeInput::new(&ir, None)).unwrap();
    let lowering = plan.report().lowering().unwrap();
    assert!(lowering.freeze_boundaries.is_empty());
    assert_eq!(lowering.features.len(), 2);
    for (row, (source, target)) in lowering
        .features
        .iter()
        .zip([("Outline", "Sketch"), ("Boss", "Pad")])
    {
        assert_eq!(row.source_feature, design::feature_id(source));
        assert_eq!(row.source_name.as_ref().unwrap().as_str(), source);
        assert_eq!(
            row.source_operation,
            FeatureOperationKind::from_operation(
                &design::feature(&mut ir, source).definition.operation
            )
        );
        assert_eq!(row.outcome, LoweringOutcome::Editable);
        assert_eq!(row.target_features, [NonBlankString::new(target).unwrap()]);
    }
    let mut bytes = Vec::new();
    plan.write_to(&mut bytes).unwrap();
    let xml = xml_text(&bytes);
    let doc = roxmltree::Document::parse(&xml).unwrap();
    let length = doc
        .descendants()
        .find(|node| object_name(*node) == Some("Pad") && node.attribute("name") == Some("Length"))
        .unwrap();
    assert_eq!(
        length.first_element_child().unwrap().attribute("value"),
        Some("8")
    );
    let decoded = check_native_redecode(&bytes);
    assert!(decoded.geometry.bodies.is_empty());
    let cells = decoded.design.spreadsheets[0].cells();
    let definition = |id: &ParameterId| {
        &decoded
            .design
            .parameters
            .iter()
            .find(|p| &p.id == id)
            .unwrap()
            .definition
    };
    assert_eq!(
        definition(&cells[1].parameter),
        &formula(expression, &[&cells[0].parameter, &cells[2].parameter])
    );
    let pad = decoded
        .design
        .parameters
        .iter()
        .find(|p| p.id.as_str().ends_with("#Pad:Length"))
        .unwrap();
    assert_eq!(pad.definition, formula("$0", &[&cells[1].parameter]));
}

#[test]
fn arithmetic_rejects_domain_errors_and_incompatible_quantities_despite_caches() {
    let mut ir = authored_design(false);
    for text in ["$0 / 0", "$0 / 1[mm]", "$0 + 1[deg]"] {
        ir.design.parameters[0].definition = formula(text, &[&ir.design.parameters[1].id]);
        expect_bodies_without_history(&ir);
    }
}

#[test]
fn a_parameter_that_closes_a_cycle_is_written_as_its_stored_value() {
    let mut ir = authored_design(false);
    let ids = [0, 1].map(|index: usize| ir.design.parameters[index].id.clone());
    ir.design.parameters[0].definition = formula("$0 + 1[mm]", &[&ids[1]]);
    ir.design.parameters[1].definition = formula("$0 * 2", &[&ids[0]]);
    let plan = FcstdCodec
        .plan(EncodeInput::new(&ir, None))
        .expect("parametric FCStd plan");
    let broken = losses_of(plan.report(), "dependency.cycle-broken");
    let first = ids.iter().min().unwrap();
    assert!(
        matches!(broken.as_slice(), [message] if message.contains(first.as_str())),
        "{broken:?}"
    );
    assert!(losses_of(plan.report(), "writer.history-omitted").is_empty());
    check_native_redecode(&encoded(&ir));
    for parameter in &mut ir.design.parameters {
        if parameter.id == *first {
            parameter.value = None;
        }
    }
    let plan = FcstdCodec
        .plan(EncodeInput::new(&ir, None))
        .expect("parametric FCStd plan");
    let broken = losses_of(plan.report(), "dependency.cycle-broken");
    let other = ids.iter().max().unwrap();
    assert!(
        matches!(broken.as_slice(), [message] if message.contains(other.as_str())),
        "{broken:?}"
    );
    assert!(losses_of(plan.report(), "writer.history-omitted").is_empty());
    check_native_redecode(&encoded(&ir));
    for parameter in &mut ir.design.parameters {
        parameter.value = None;
    }
    expect_bodies_without_history(&ir);
}

#[test]
fn negated_pad_preserves_the_sign_and_power_on_the_live_cell() {
    let mut ir = authored_design(false);
    let height = ir.design.parameters[0].id.clone();
    let text = "-($0 ^ 2) / 2[mm]";
    ir.design.parameters[0].definition = formula(text, &[&ir.design.parameters[1].id]);
    let Some(Span::Between { end, .. }) = &mut design::extrude(&mut ir, "Pad").span else {
        panic!("unexpected branch")
    };
    **end = Limit::Amount(Dimension::Negated(height));
    let bytes = encoded(&ir);
    let xml = xml_text(&bytes);
    let doc = roxmltree::Document::parse(&xml).unwrap();
    assert!(doc.descendants().any(|node| {
        object_name(node) == Some("Pad")
            && node.attribute("path") == Some("Length")
            && node.attribute("expression") == Some("-Parameters.p_1")
    }));
    let decoded = check_native_redecode(&bytes);
    let cells = decoded.design.spreadsheets[0].cells();
    let first = decoded
        .design
        .parameters
        .iter()
        .find(|p| p.id == cells[0].parameter)
        .unwrap();
    assert_eq!(first.definition, formula(text, &[&cells[1].parameter]));
}

#[test]
fn foreign_settings_do_not_change_the_archive_or_losses_but_native_options_still_refuse() {
    let mut ir = authored_design(false);
    let codec = cadmpeg_core::codec_id!("other");
    let key = CodecName::new(&codec, "visible").unwrap();
    let flag = NativeOption::Bool(Dimension::Literal(false));
    let SketchPlane::Placed(plane) = &mut ir.design.sketches[0].plane else {
        panic!("unexpected branch")
    };
    plane.mode = Some(SourceMode {
        codec,
        method: NativeNameValue::Text(NonBlankString::new("Plane").unwrap()),
        native_options: std::collections::BTreeMap::new(),
        source_settings: std::collections::BTreeMap::new(),
    });
    let base = parametric_plan(&ir).unwrap();
    let SketchPlane::Placed(plane) = &mut ir.design.sketches[0].plane else {
        panic!("unexpected branch")
    };
    plane
        .mode
        .as_mut()
        .unwrap()
        .source_settings
        .insert(key.clone(), flag.clone());
    ir.design.parameters[0]
        .source_settings
        .insert(key.clone(), flag.clone());
    ir.design.sketches[0]
        .source_settings
        .insert(key.clone(), flag.clone());
    ir.design.sketch_entities[0]
        .source_settings
        .insert(key.clone(), flag.clone());
    ir.design.sketch_constraints[0]
        .source_settings
        .insert(key.clone(), flag.clone());
    design::extrude(&mut ir, "Pad")
        .source_settings
        .insert(key.clone(), flag.clone());
    let with_settings = parametric_plan(&ir).unwrap();
    assert_eq!(base.bytes, with_settings.bytes);
    assert_eq!(base.losses, with_settings.losses);
    let rows = with_settings.lowering.unwrap().features;
    assert_eq!(rows.len(), ir.design.features.len());
    for (row, name) in rows
        .iter()
        .zip(["Parameters", "Sketch", "Pad", "Sketch001", "Pocket"])
    {
        assert_eq!(row.source_feature, design::feature_id(name));
        assert_eq!(row.target_features, [NonBlankString::new(name).unwrap()]);
        assert_eq!(row.outcome, LoweringOutcome::Editable);
    }
    let last = ir.design.sketch_constraints.len() - 1;
    ir.design.sketch_constraints[last]
        .native_options
        .insert(key.clone(), flag.clone());
    expect_history_without_last_relation(&ir);
    ir.design.sketch_constraints[last].native_options.clear();
    design::extrude(&mut ir, "Pad")
        .native_options
        .insert(key, flag);
    expect_bodies_without_history(&ir);
}

#[test]
fn loop_region_must_resolve_to_the_entire_single_profile() {
    let mut ir = single_profile();
    let pick = |outer, holes| {
        design::picked(PickTarget::SketchLoopRegion {
            sketch: design::sketch_id("Profile"),
            outer,
            holes,
        })
    };
    let edge = BoundaryUse::whole(design::entity_id("Profile-0"));
    ir.design.sketches[0].loops = vec![SketchLoop::Unread, SketchLoop::Boundary(vec![edge])];
    design::extrude(&mut ir, "Boss").profile = pick(1, vec![]);
    let decoded = check_native_redecode(&encoded(&ir));
    assert!(decoded
        .design
        .features
        .iter()
        .any(|feature| matches!(feature.definition.operation, FeatureOperation::Extrude(_))));
    for (outer, holes) in [(0, vec![]), (2, vec![]), (1, vec![1]), (1, vec![0])] {
        design::extrude(&mut ir, "Boss").profile = pick(outer, holes);
        expect_bodies_without_history(&ir);
    }
}

fn append_annulus(ir: &mut cadmpeg_ir::CadIr, offset: f64) {
    ir.design.sketch_entities.push(design::entity(
        &design::sketch_id("Sketch001"),
        "Sketch001-inner",
        design::circle([6.0 + offset, 5.0], 1.0),
    ));
}

#[test]
fn every_level_maps_to_one_level_only_for_a_single_profile_loop() {
    let mut ir = authored_design(false);
    design::extrude(&mut ir, "Pad").loops = Some(LoopNesting::EveryLevel);
    design::extrude(&mut ir, "Pocket").loops = Some(LoopNesting::EveryLevel);
    let decoded = check_native_redecode(&encoded(&ir));
    let rules = decoded.design.features.iter().filter_map(|feature| {
        let FeatureOperation::Extrude(extrude) = &feature.definition.operation else {
            return None;
        };
        extrude.loops
    });
    assert!(rules.eq([LoopNesting::OneLevel; 2]));
    append_annulus(&mut ir, 0.0);
    expect_bodies_without_history(&ir);
}

#[test]
fn bodies_are_written_without_each_unsupported_history() {
    let base = authored_design(false);

    let mut unresolved_target = base.clone();
    design::extrude(&mut unresolved_target, "Pocket")
        .output
        .boolean = Some(Boolean::Apply {
        op: BooleanOp::Cut,
        targets: None,
    });
    expect_bodies_without_history(&unresolved_target);

    let mut annulus = base.clone();
    append_annulus(&mut annulus, 0.0);
    expect_bodies_without_history(&annulus);

    let mut multiple_regions = base.clone();
    append_annulus(&mut multiple_regions, 10.0);
    expect_bodies_without_history(&multiple_regions);

    let mut fragmented = base.clone();
    let broken = fragmented
        .design
        .sketch_entities
        .iter_mut()
        .find(|entity| entity.id == design::entity_id("Sketch-0"))
        .expect("first profile edge");
    let EntityDefinition::Free(PlanarCurve::Line { end, .. }) = &mut broken.definition else {
        panic!("first profile edge is a line")
    };
    *end = design::point(23.0, 0.0);
    expect_bodies_without_history(&fragmented);

    let mut symmetric = base.clone();
    design::extrude(&mut symmetric, "Pad").span = Some(Span::Symmetric {
        amount: Some(Dimension::Literal(Length::new(10.0).unwrap())),
        measure: None,
        limit: None,
    });
    expect_bodies_without_history(&symmetric);

    let mut draft = base.clone();
    design::extrude(&mut draft, "Pad").draft = Some(ExtrudeDraft {
        end: None,
        start: None,
        neutral: None,
        holes: None,
    });
    expect_bodies_without_history(&draft);

    let mut suppressed = base.clone();
    design::feature(&mut suppressed, "Pad").suppressed = Some(Dimension::Literal(true));
    expect_bodies_without_history(&suppressed);

    let mut rolled_back = base.clone();
    let pad = design::feature_id("Pad");
    let Container::Ordered { rollback, .. } = &mut rolled_back.design.containers[0] else {
        panic!("timeline is ordered")
    };
    *rollback = Some(Rollback::Before(Member::Feature(pad)));
    expect_bodies_without_history(&rolled_back);

    for dialect in [ExpressionDialect::FreeCad, ExpressionDialect::Spreadsheet] {
        let mut source_expression = base.clone();
        let parameter = &mut source_expression.design.parameters[0];
        parameter.definition = ParameterDefinition::Expression(Expression::Source {
            dialect,
            tokens: vec![ExpressionToken::Text("10 mm".to_owned())],
            unplaced: Vec::new(),
        });
        parameter.value = None;
        expect_bodies_without_history(&source_expression);
    }

    for (fragment, holes) in [(Some(Fragment::of(0, 2)), false), (None, true)] {
        let mut selection = base.clone();
        let boundary = BoundaryUse {
            fragment,
            ..BoundaryUse::whole(design::entity_id("Sketch001-0"))
        };
        let inner = if holes {
            append_annulus(&mut selection, 0.0);
            vec![vec![BoundaryUse::whole(design::entity_id(
                "Sketch001-inner",
            ))]]
        } else {
            Vec::new()
        };
        design::extrude(&mut selection, "Pocket").profile =
            design::picked(PickTarget::SketchRegion {
                sketch: design::sketch_id("Sketch001"),
                region: SketchRegion {
                    outer: vec![boundary],
                    holes: inner,
                },
            });
        expect_bodies_without_history(&selection);
    }

    let mut unsupported_fillet = base.clone();
    design::push_feature(
        &mut unsupported_fillet,
        "Fillet",
        FeatureOperation::Fillet(Box::new(cadmpeg_ir::design::ops::dressup::Fillet {
            sets: Vec::new(),
            controls: cadmpeg_ir::design::ops::dressup::BlendControls {
                corner_style: None,
                corners: Vec::new(),
                limits: Vec::new(),
                keep: None,
                transitions: Vec::new(),
                overflow: None,
                keep_features: None,
                round_corners: None,
            },
            native_options: std::collections::BTreeMap::new(),
            source_settings: std::collections::BTreeMap::new(),
        })),
    );
    expect_bodies_without_history(&unsupported_fillet);

    let mut parameter_only = design::cube();
    let body = parameter_only.geometry.bodies[0].id.clone();
    parameter_only.design.scopes[0].unproduced.insert(body);
    set_parameter_sheet(&mut parameter_only);
    expect_bodies_without_history(&parameter_only);

    let mut two_bodies = authored_design(true);
    let bytes = encoded(&two_bodies);
    let xml = xml_text(&bytes);
    let doc = roxmltree::Document::parse(&xml).unwrap();
    let base = doc
        .descendants()
        .find(|node| node.attribute("name") == Some("BaseFeature"))
        .unwrap();
    assert_eq!(object_name(base), Some("Pocket"));
    assert_eq!(
        base.first_element_child().unwrap().attribute("value"),
        Some("Pad")
    );
    design::extrude(&mut two_bodies, "Pocket").output.boolean = Some(Boolean::Apply {
        op: BooleanOp::Cut,
        targets: None,
    });
    expect_bodies_without_history(&two_bodies);
}

/// A drafted pad of 10 mm, which has no `FreeCAD` form, and a pocket in it
/// whose depth a parameter drives. The document stores the cube that the pad
/// makes.
fn pocket_in_a_stored_pad() -> cadmpeg_ir::CadIr {
    let mut ir = design::cube();
    let depth = set_parameter_sheet_of(&mut ir, 5.0);
    add_rectangle(&mut ir, "Sketch", 0.0, 10.0, 10.0);
    add_pad(
        &mut ir,
        "Pad",
        "Sketch",
        Dimension::Literal(Length::new(10.0).unwrap()),
    );
    design::extrude(&mut ir, "Pad").draft = Some(ExtrudeDraft {
        end: None,
        start: None,
        neutral: None,
        holes: None,
    });
    store_cube_after(&mut ir, "Pad", EvaluationStatus::Current);
    design::push_sketch(
        &mut ir,
        "Sketch001",
        frame_at_z(10.0),
        vec![design::circle([6.0, 5.0], 2.0)],
    );
    add_pocket(&mut ir, Some(design::feature_id("Pad")));
    let Some(Span::Between { end, .. }) = &mut design::extrude(&mut ir, "Pocket").span else {
        panic!("test pocket has a blind span")
    };
    **end = Limit::Amount(depth);
    ir
}

/// Stores the geometry of the document as the state after `feature`.
fn store_cube_after(ir: &mut cadmpeg_ir::CadIr, feature: &str, status: EvaluationStatus) {
    let records = ir.geometry.clone();
    ir.design.evaluations.push(Evaluation {
        id: format!("synthetic:test:evaluation#{feature}")
            .try_into()
            .expect("an id"),
        scope: ir.design.scopes[0].definition.clone(),
        configuration: None,
        of: Evaluated::State(Position::After(Member::Feature(design::feature_id(
            feature,
        )))),
        status,
        content: Some(StateContent {
            base: StateBase::Empty,
            delta: StateDelta {
                records,
                ..Default::default()
            },
        }),
        native_ref: None,
    });
}

#[test]
fn features_behind_a_stored_state_stay_live() {
    let ir = pocket_in_a_stored_pad();
    let plan = FcstdCodec
        .plan(EncodeInput::new(&ir, None))
        .expect("the pocket is written over the stored pad");
    let report = plan.report();
    assert!(losses_of(report, "writer.history-omitted").is_empty());
    let frozen = losses_of(report, "writer.history-frozen");
    assert_eq!(frozen.len(), 1, "{frozen:?}");
    assert!(
        frozen[0].contains(design::feature_id("Pad").as_str()) && frozen[0].contains("draft"),
        "{frozen:?}"
    );
    assert!(
        !frozen[0].contains(design::feature_id("Pocket").as_str()),
        "{frozen:?}"
    );
    let lowering = report.lowering().expect("a row per feature");
    let outcome = |key: &str| {
        lowering
            .features
            .iter()
            .find(|row| row.source_feature == design::feature_id(key))
            .map(|row| row.outcome)
            .expect("a row")
    };
    assert_ne!(outcome("Pocket"), LoweringOutcome::Omitted);
    assert_ne!(outcome("Sketch001"), LoweringOutcome::Omitted);
    assert_eq!(lowering.freeze_boundaries.len(), 1);

    let mut bytes = Vec::new();
    plan.write_to(&mut bytes).expect("write the document");
    let xml = xml_text(&bytes);
    let document = roxmltree::Document::parse(&xml).unwrap();
    let types: Vec<_> = document
        .descendants()
        .filter(|node| node.has_tag_name("Object"))
        .filter_map(|node| node.attribute("type"))
        .collect();
    for (kind, count) in [
        ("Part::Feature", 1),
        ("PartDesign::FeatureBase", 1),
        ("PartDesign::Body", 1),
        ("PartDesign::Pocket", 1),
        ("PartDesign::Pad", 0),
    ] {
        assert_eq!(
            types.iter().filter(|held| **held == kind).count(),
            count,
            "{kind}: {types:?}"
        );
    }
    let bases: Vec<_> = document
        .descendants()
        .filter(|node| node.attribute("name") == Some("BaseFeature"))
        .filter(|node| node.has_tag_name("Property"))
        .map(|node| {
            (
                object_name(node).unwrap(),
                node.first_element_child().unwrap().attribute("value"),
            )
        })
        .collect();
    assert!(bases.contains(&("BaseFeature", Some("StoredGeometry"))));
    assert!(bases.contains(&("Body", Some("StoredGeometry"))));
    assert!(
        bases.contains(&("Pocket", Some("BaseFeature"))),
        "{bases:?}"
    );
}

#[test]
fn a_state_that_stands_for_nothing_does_not_carry_a_history() {
    let mut stale = pocket_in_a_stored_pad();
    stale.design.evaluations[0].status = EvaluationStatus::Stale;
    expect_bodies_without_history(&stale);

    let mut last = pocket_in_a_stored_pad();
    last.design.evaluations.clear();
    store_cube_after(&mut last, "Pocket", EvaluationStatus::Current);
    expect_bodies_without_history(&last);
}

#[test]
fn parametric_live_stored_base_rebuilds_and_takes_parameter_edits() {
    let Some(cli) = freecad_cli_path().expect("valid FreeCAD CLI selection") else {
        return;
    };
    let archive = output_directory("stored-base").join("stored-base.FCStd");
    fs::write(&archive, encoded(&pocket_in_a_stored_pad())).expect("write the archive");
    let shape = |depth: f64| {
        let hole = std::f64::consts::PI * 4.0 * depth;
        let volume = 1000.0 - hole;
        cadmpeg_core::json!({"Body": {
            "solids": 1,
            "faces": 8,
            "volume": volume,
            "bounds": [0.0, 0.0, 0.0, 10.0, 10.0, 10.0],
            "center_of_mass": [
                (5000.0 - hole * 6.0) / volume,
                5.0,
                (5000.0 - hole * (10.0 - depth / 2.0)) / volume
            ]
        }})
    };
    let expectations = cadmpeg_core::json!({
        "stored": ["StoredGeometry"],
        "dependencies": {"Body": ["StoredGeometry", "BaseFeature"]},
        "shapes": shape(5.0),
        "edit": {
            "sheet": "Parameters",
            "alias": "p_1",
            "before": "=5 mm",
            "value": "=8 mm",
            "dependent_object": "Pocket",
            "dependent_property": "Length",
            "dependent_expression": "Parameters.p_1",
            "after": {"shapes": shape(8.0)}
        }
    });
    assert_verifier_success(&run_verifier(&cli, &archive, &expectations));
}

fn single_profile() -> cadmpeg_ir::CadIr {
    let mut ir = design::cube();
    design::push_sketch(
        &mut ir,
        "Profile",
        frame_at_z(0.0),
        vec![design::circle([0.0, 0.0], 10.0)],
    );
    design::push_extrusion(&mut ir, "Boss", "Profile", Boolean::NewBody, 10.0);
    for (id, curve) in [
        ("point", PlanarCurve::Point(design::point(-5.0, 0.0))),
        ("line", design::line([0.0, 0.0], [5.0, 0.0])),
    ] {
        let mut entity = design::entity(&design::sketch_id("Profile"), id, curve);
        entity.construction = Some(true);
        ir.design.sketch_entities.push(entity);
    }
    ir
}

fn distance(
    along: Option<DistanceAxis<Planar>>,
    value: Dimension<Length>,
) -> SketchRelation<Planar> {
    SketchRelation::Distance {
        a: Operand::Frame(PrincipalEntity::Origin),
        b: Operand::Entity(design::entity_id("point")),
        along,
        doubled: None,
        value,
    }
}

/// The history is written, and only the last constraint record is left out and named.
fn expect_history_without_last_relation(ir: &cadmpeg_ir::CadIr) {
    let plan = FcstdCodec.plan(EncodeInput::new(ir, None)).unwrap();
    assert!(losses_of(plan.report(), "writer.history-omitted").is_empty());
    let mut without = ir.clone();
    let left_out = without
        .design
        .sketch_constraints
        .pop()
        .expect("a constraint");
    let named = losses_of(plan.report(), "writer.record-omitted")
        .iter()
        .filter(|message| message.contains(left_out.id.as_str()))
        .count();
    assert_eq!(named, 1, "{}", left_out.id);
    let written = encoded(ir);
    assert_eq!(xml_text(&written), xml_text(&encoded(&without)));
    let decoded = check_native_redecode(&written);
    assert!(decoded
        .design
        .features
        .iter()
        .any(|feature| matches!(feature.definition.operation, FeatureOperation::Extrude(_))));
}

fn without_bodies(mut ir: cadmpeg_ir::CadIr) -> cadmpeg_ir::CadIr {
    ir.geometry = cadmpeg_ir::document::Topology::default();
    ir.model.product_definitions[0].bodies.clear();
    ir.design.scopes[0].current.clear();
    ir
}

/// Writes `ir`, whose history states a suppressed feature and which has no body
/// that `FreeCAD` can hold, and returns the omitted records.
fn written_without_a_body(ir: &cadmpeg_ir::CadIr) -> Vec<String> {
    let plan = FcstdCodec
        .plan(EncodeInput::new(ir, None))
        .expect("the document is written without its history");
    let lost = losses_of(plan.report(), "writer.history-omitted");
    assert_eq!(lost.len(), 1, "{lost:?}");
    assert!(lost[0].contains("suppressed"), "{lost:?}");
    assert_eq!(losses_of(plan.report(), "output.empty").len(), 1);
    let omitted = losses_of(plan.report(), "writer.record-omitted")
        .into_iter()
        .map(str::to_owned)
        .collect();
    let mut bytes = Vec::new();
    plan.write_to(&mut bytes).expect("write the document");
    let decoded = FcstdCodec
        .decode(&mut Cursor::new(&bytes), &DecodeOptions::default())
        .expect("decode the document");
    assert!(decoded.ir().geometry.bodies.is_empty());
    omitted
}

#[test]
fn an_unsupported_history_without_a_body_is_written_empty() {
    let mut ir = without_bodies(authored_design(false));
    encoded(&ir);
    design::feature(&mut ir, "Pad").suppressed = Some(Dimension::Literal(true));
    written_without_a_body(&ir);
}

#[test]
fn an_unsupported_history_whose_bodies_have_no_freecad_form_is_written_empty() {
    let mut ir = authored_design(false);
    design::feature(&mut ir, "Pad").suppressed = Some(Dimension::Literal(true));
    for coedge in &mut ir.geometry.coedges {
        coedge.use_curve = Some(CoedgeUseCurve {
            curve: ir.geometry.curves[0].id.clone(),
            parameter_range: ParameterInterval::new([0.0, 1.0]).unwrap(),
        });
    }
    let omitted = written_without_a_body(&ir);
    let body = ir.geometry.bodies[0].id.as_str();
    assert!(
        omitted.iter().any(|message| message.contains(body)),
        "{omitted:?}"
    );
}

type Edit = fn(&mut cadmpeg_ir::CadIr);

fn absent() -> ParameterId {
    ParameterId::mint("synthetic:test:parameter#absent").expect("parameter id")
}

fn unread_option() -> [(CodecName, NativeOption); 1] {
    let key = CodecName::new(&cadmpeg_core::codec_id!("test"), "option").expect("option key");
    [(key, NativeOption::Integer(Dimension::Literal(7)))]
}

fn malformed_edits() -> [(Edit, &'static str); 14] {
    [
        (
            |ir| ir.design.features.push(ir.design.features[0].clone()),
            "duplicate container or feature id",
        ),
        (
            |ir| ir.design.parameters.push(ir.design.parameters[0].clone()),
            "duplicate parameter id",
        ),
        (
            |ir| ir.design.sketches.push(ir.design.sketches[0].clone()),
            "duplicate sketch",
        ),
        (
            |ir| {
                let entity = ir.design.sketch_entities[0].clone();
                ir.design.sketch_entities.push(entity);
            },
            "duplicate entity",
        ),
        (
            |ir| ir.design.sketch_entities[0].sketch = design::sketch_id("Absent"),
            "has no sketch",
        ),
        (
            |ir| ir.design.sketch_constraints[0].sketch = design::sketch_id("Absent"),
            "has no sketch",
        ),
        (
            |ir| ir.design.sketches[0].owner = design::feature_id("Absent"),
            "unresolved owner",
        ),
        (
            |ir| {
                design::feature(ir, "Sketch").definition.operation =
                    FeatureOperation::Sketch(design::sketch_id("Absent"));
            },
            "has no sketch",
        ),
        (
            |ir| {
                let Container::Ordered { members, .. } = &mut ir.design.containers[0] else {
                    panic!("timeline is ordered")
                };
                members.push(Member::Feature(design::feature_id("Absent")));
            },
            "missing or repeated feature",
        ),
        (
            |ir| {
                ir.design.parameters[0].owner =
                    Some(ParameterOwner::Feature(design::feature_id("Absent")));
            },
            "unresolved owner",
        ),
        (
            |ir| {
                ir.design.parameters[0].definition = formula("$0", &[&absent()]);
            },
            "unresolved parameter reference",
        ),
        (
            |ir| {
                design::extrude(ir, "Pad").profile =
                    design::picked(PickTarget::Sketch(design::sketch_id("Absent")));
            },
            "has no sketch",
        ),
        (
            |ir| {
                design::extrude(ir, "Pad").span = Some(Span::Between {
                    start: Box::new(Limit::AtOrigin),
                    end: Box::new(Limit::Amount(Dimension::Parameter(absent()))),
                });
            },
            "has no parameter",
        ),
        (
            |ir| {
                let relation = &mut ir.design.sketch_constraints[0].relation;
                *relation = SketchRelation::Radial {
                    of: design::entity_id("Sketch001-0"),
                    measure: RadialMeasure::Radius,
                    value: Dimension::Parameter(absent()),
                };
            },
            "has no parameter",
        ),
    ]
}

#[test]
fn a_malformed_history_is_refused_although_the_document_has_bodies() {
    let unsupported: [Edit; 4] = [
        |_| (),
        |ir| ir.design.scopes[0].unstated = Some(cadmpeg_ir::topology::Unstated::Members),
        |ir| {
            design::extrude(ir, "Pad")
                .native_options
                .extend(unread_option());
        },
        |ir| design::feature(ir, "Pad").suppressed = Some(Dimension::Literal(true)),
    ];
    for (at, (malform, text)) in malformed_edits().into_iter().enumerate() {
        for also in unsupported {
            let mut ir = authored_design(false);
            also(&mut ir);
            malform(&mut ir);
            assert!(!ir.geometry.bodies.is_empty());
            let Err(refused) = FcstdCodec.plan(EncodeInput::new(&ir, None)) else {
                panic!("edit {at}: {text}: a malformed history gives no file")
            };
            assert!(refused.to_string().contains(text), "{text}: {refused}");
            assert!(matches!(
                parametric_plan(&ir),
                Err(cadmpeg_core::CodecError::Malformed(_))
            ));
        }
    }
}

#[test]
fn bodies_are_written_where_a_model_attribute_owns_a_parameter() {
    let mut ir = authored_design(false);
    let id: cadmpeg_ir::ids::AttributeId = "synthetic:test:attribute#Height"
        .try_into()
        .expect("identity");
    let parameter = &mut ir.design.parameters[0];
    parameter.owner = Some(ParameterOwner::Attribute(id.clone()));
    let value = AttributeValue::Parameter(parameter.id.clone());
    ir.model.attributes.push(SourceAttribute {
        id,
        target: AttributeTarget::Body(ir.geometry.bodies[0].id.clone()).into(),
        name: "Height".into(),
        values: vec![Some(value)],
    });
    expect_bodies_without_history(&ir);
}

#[test]
fn bodies_of_a_stale_state_are_written_with_the_stale_loss() {
    let mut ir = authored_design(false);
    design::feature(&mut ir, "Pad").suppressed = Some(Dimension::Literal(true));
    let at = Position::After(Member::Feature(design::feature_id("Pocket")));
    ir.design.scopes[0].current = vec![CurrentState {
        at,
        status: EvaluationStatus::Stale,
        bodies: vec![ir.geometry.bodies[0].id.clone()],
        poses: std::collections::BTreeMap::new(),
        native_ref: None,
    }];
    expect_bodies_without_history(&ir);
    let plan = FcstdCodec.plan(EncodeInput::new(&ir, None)).unwrap();
    let stale = losses_of(plan.report(), "evaluation.stale");
    assert_eq!(stale.len(), 1, "{stale:?}");
    assert!(stale[0].contains(design::feature_id("Pocket").as_str()));
}

fn cell_content(bytes: &[u8], alias: &str) -> String {
    let xml = xml_text(bytes);
    let document = roxmltree::Document::parse(&xml).expect("valid Document.xml");
    let cell = document
        .descendants()
        .find(|node| node.has_tag_name("Cell") && node.attribute("alias") == Some(alias))
        .expect("parameter cell");
    cell.attribute("content").expect("cell content").to_owned()
}

/// Neutral formulas of the length `$0`, and the cells that hold them where
/// `A2` holds the length.
const FORMULAS: &[(&str, &str)] = &[
    (
        "if($0 > 1[mm], max($0, 3[mm]), 2[mm])",
        "=((A2 > 1 mm) ? max(A2; 3 mm) : 2 mm)",
    ),
    (
        "if($0 > 1[mm] and not ($0 == 3[mm]), $0, 2[mm])",
        "=((((A2 > 1 mm) ? ((((A2 == 3 mm) ? 0 : 1) == 1) ? 1 : 0) : 0) == 1) ? A2 : 2 mm)",
    ),
    (
        "if($0 < 1[mm] or $0 >= 2[mm], $0, 5[mm])",
        "=((((A2 < 1 mm) ? 1 : ((A2 >= 2 mm) ? 1 : 0)) == 1) ? A2 : 5 mm)",
    ),
    ("abs(sin(30[deg])) * $0", "=(abs(sin(30 deg)) * A2)"),
    ("mod($0, 3[mm])", "=(A2 - trunc(A2 / 3 mm) * 3 mm)"),
    (
        "5[mm] + mod(-$0, 3[mm])",
        "=(5 mm + (-(A2) - trunc(-(A2) / 3 mm) * 3 mm))",
    ),
    ("if(true, $0, 5[mm])", "=((1 == 1) ? A2 : 5 mm)"),
    ("ln(e) * $0", "=(log(e) * A2)"),
    ("ceil($0 / 3[mm]) * 1[mm]", "=(ceil((A2 / 3 mm)) * 1 mm)"),
    (
        "sign($0) * 3[mm]",
        "=(((A2 > -(A2)) ? 1 : ((A2 < -(A2)) ? -1 : 0)) * 3 mm)",
    ),
    ("$0 * (2[kg] / 1[g])", "=(A2 * (2 kg / 1 g))"),
    ("6[mm^2] / $0", "=((6 mm^2) / A2)"),
    (
        "$0 * (6[mm*kg] / 3[mm*kg])",
        "=(A2 * ((6 (mm*kg)) / (3 (mm*kg))))",
    ),
    ("$0 * tan(50[grad])", "=(A2 * tan(50 gon))"),
    ("$0 * tan(30[arcmin])", "=(A2 * tan(30 M))"),
    ("$0 * tan(30[arcsec])", "=(A2 * tan(30 AS))"),
    ("$0 * tan(0.125[rev])", "=(A2 * tan(45 deg))"),
];

fn formula_document(ir: &mut cadmpeg_ir::CadIr, text: &str) -> Vec<u8> {
    ir.design.parameters[0].definition = formula(text, &[&ir.design.parameters[1].id]);
    ir.design.parameters[0].value = None;
    let plan = FcstdCodec.plan(EncodeInput::new(ir, None)).unwrap();
    for code in ["parameter.flattened", "writer.history-omitted"] {
        let losses = losses_of(plan.report(), code);
        assert!(losses.is_empty(), "{text}: {losses:?}");
    }
    let mut bytes = Vec::new();
    plan.write_to(&mut bytes).unwrap();
    bytes
}

#[test]
fn functions_and_conditions_are_written_in_the_freecad_expression_language() {
    let mut ir = authored_design(false);
    for (text, expected) in FORMULAS {
        let bytes = formula_document(&mut ir, text);
        assert_eq!(cell_content(&bytes, "p_1"), *expected, "{text}");
        check_native_redecode(&bytes);
    }
}

#[test]
fn parametric_live_freecad_computes_the_value_of_each_formula() {
    let Some(cli) = freecad_cli_path().expect("valid FreeCAD CLI selection") else {
        return;
    };
    let directory = output_directory("formulas");
    let mut ir = authored_design(false);
    for (index, (text, _)) in FORMULAS.iter().enumerate() {
        let bytes = formula_document(&mut ir, text);
        fs::write(directory.join(format!("{index}.FCStd")), bytes).expect("write the document");
    }
    let output = run_script(
        &cli,
        &directory,
        r#"import FreeCAD as App
import os

directory = os.environ["CADMPEG_FREECAD_DIRECTORY"]
index = 0
while os.path.exists(os.path.join(directory, f"{index}.FCStd")):
    document = App.openDocument(os.path.join(directory, f"{index}.FCStd"))
    sheet = document.getObject("Parameters")
    sheet.touch()
    document.recompute()
    value = sheet.get("p_1")
    print("\nCELL", index, value.Value, *value.Unit.Signature, flush=True)
    App.closeDocument(document.Name)
    index += 1
"#,
    );
    let cells = output
        .lines()
        .filter_map(|line| line.strip_prefix("CELL "))
        .collect::<Vec<_>>();
    assert_eq!(cells.len(), FORMULAS.len(), "{output}");
    let Some(ParameterValue::Number(length)) = ir.design.parameters[1].value else {
        panic!("the length has a value")
    };
    for ((text, _), cell) in FORMULAS.iter().zip(cells) {
        let words = cell.split(' ').collect::<Vec<_>>();
        assert_eq!(words[2..5], ["1", "0", "0"], "{text}: a length: {cell}");
        let ParameterDefinition::Expression(Expression::Neutral(tree)) =
            formula(text, &[&ir.design.parameters[1].id])
        else {
            panic!("a neutral formula")
        };
        let evaluated = evaluate(&tree.0, &mut |_| {
            Some(Value::Number {
                value: length,
                quantity: Quantity::LENGTH,
            })
        });
        let Ok(Value::Number { value, .. }) = evaluated else {
            panic!("{text}: {evaluated:?}")
        };
        let computed: f64 = words[1].parse().expect("a number");
        assert!((computed - value.get()).abs() < 1e-9, "{text}: {cell}");
    }
}

#[test]
fn an_expression_without_a_freecad_form_is_written_as_its_stored_value() {
    let base = authored_design(false);
    let radius = &base.design.parameters[1].id;
    let source = |dialect| {
        ParameterDefinition::Expression(Expression::Source {
            dialect,
            tokens: vec![ExpressionToken::Text("height()".to_owned())],
            unplaced: Vec::new(),
        })
    };
    for (definition, reason) in [
        (source(ExpressionDialect::FreeCad), "Expression::Source"),
        (source(ExpressionDialect::Spreadsheet), "Expression::Source"),
    ] {
        let mut ir = base.clone();
        ir.design.parameters[0].definition = definition;
        ir.design.parameters[1].definition = formula("$0 / 5", &[&base.design.parameters[0].id]);
        let plan = FcstdCodec.plan(EncodeInput::new(&ir, None)).unwrap();
        assert!(losses_of(plan.report(), "writer.history-omitted").is_empty());
        let flattened = losses_of(plan.report(), "parameter.flattened");
        assert_eq!(flattened.len(), 1, "{flattened:?}");
        assert!(flattened[0].contains(ir.design.parameters[0].id.as_str()));
        assert!(flattened[0].contains(reason), "{flattened:?}");
        assert!(!flattened[0].contains(radius.as_str()), "{flattened:?}");
        let mut bytes = Vec::new();
        plan.write_to(&mut bytes).unwrap();
        assert_eq!(cell_content(&bytes, "p_1"), "=10 mm");
        assert_eq!(cell_content(&bytes, "p_2"), "=(A1 / 5)");
        check_native_redecode(&bytes);

        ir.design.parameters[0].value = None;
        expect_bodies_without_history(&ir);
    }
}

#[test]
fn a_driven_parameter_is_written_as_a_reference_constraint() {
    let mut ir = authored_design(false);
    ir.design.parameters[1].definition = ParameterDefinition::Driven;
    let plan = FcstdCodec.plan(EncodeInput::new(&ir, None)).unwrap();
    assert!(losses_of(plan.report(), "writer.history-omitted").is_empty());
    let mut bytes = Vec::new();
    plan.write_to(&mut bytes).unwrap();
    let xml = xml_text(&bytes);
    let doc = roxmltree::Document::parse(&xml).unwrap();
    let radius = doc
        .descendants()
        .find(|node| {
            object_name(*node) == Some("Sketch001") && node.attribute("Type") == Some("11")
        })
        .expect("the radius constraint");
    assert_eq!(radius.attribute("IsDriving"), Some("0"));
    assert_eq!(radius.attribute("Value"), Some("2"));
    assert!(!doc.descendants().any(|node| {
        object_name(node) == Some("Sketch001") && node.attribute("expression").is_some()
    }));
    let decoded = check_native_redecode(&bytes);
    let driven = decoded
        .design
        .parameters
        .iter()
        .filter(|parameter| parameter.definition == ParameterDefinition::Driven);
    assert_eq!(driven.count(), 1);
}

#[test]
fn a_parameter_without_a_cell_form_or_a_value_is_left_out_and_the_history_stays() {
    let mut ir = authored_design(false);
    let mut text = ir.design.parameters[0].clone();
    text.id = ParameterId::mint("synthetic:test:parameter#text").expect("parameter id");
    text.kind = Some(ValueKind::Text);
    text.definition = ParameterDefinition::Unset;
    text.value = None;
    let id = text.id.clone();
    ir.design.parameters.push(text);
    let plan = FcstdCodec.plan(EncodeInput::new(&ir, None)).unwrap();
    assert!(losses_of(plan.report(), "writer.history-omitted").is_empty());
    let flattened = losses_of(plan.report(), "parameter.flattened");
    assert!(
        matches!(flattened.as_slice(), [message] if message.contains(id.as_str())),
        "{flattened:?}"
    );
    let decoded = check_native_redecode(&encoded(&ir));
    assert_eq!(decoded.design.spreadsheets[0].cells().len(), 2);
}

#[test]
fn parametric_distance_along_frame_axes_has_no_signed_order() {
    for axis in [PrincipalEntity::XAxis, PrincipalEntity::YAxis] {
        let mut ir = single_profile();
        let relation = distance(
            Some(DistanceAxis::Along(Operand::Frame(axis))),
            Dimension::Literal(Length::new(5.0).unwrap()),
        );
        design::push_constraint(&mut ir, "Profile", "distance", relation);
        expect_history_without_last_relation(&ir);
    }
}

#[test]
fn parametric_distance_requires_positive_literal_or_parameter() {
    for mm in [0.0_f64, -5.0] {
        let mut ir = single_profile();
        let relation = distance(None, Dimension::Literal(Length::new(mm).unwrap()));
        design::push_constraint(&mut ir, "Profile", "distance", relation);
        expect_history_without_last_relation(&ir);

        let value = design::push_length(&mut ir, "Profile", "Length", mm.abs());
        if mm < 0.0 {
            let parameter = &mut ir.design.parameters[0];
            let ParameterDefinition::Expression(Expression::Neutral(Neutral(node))) =
                &mut parameter.definition
            else {
                panic!("unexpected branch")
            };
            *node = ExprNode::Unary {
                op: UnaryOp::Negate,
                operand: Box::new(node.clone()),
            };
            parameter.value = None;
        }
        ir.design.sketch_constraints[0].relation = distance(Some(DistanceAxis::Aligned), value);
        expect_history_without_last_relation(&ir);
    }
}

#[test]
fn parametric_distance_preserves_signed_components_and_positive_magnitude() {
    for (axis, mm, kind) in [
        (DistanceAxis::Aligned, 5.0, "6"),
        (DistanceAxis::Horizontal, -5.0, "7"),
        (DistanceAxis::Horizontal, 0.0, "7"),
        (DistanceAxis::Vertical, -5.0, "8"),
        (DistanceAxis::Vertical, 0.0, "8"),
    ] {
        let mut ir = single_profile();
        let relation = distance(Some(axis), Dimension::Literal(Length::new(mm).unwrap()));
        design::push_constraint(&mut ir, "Profile", "distance", relation);
        let xml = xml_text(&encoded(&ir));
        let doc = roxmltree::Document::parse(&xml).unwrap();
        let constraint = doc
            .descendants()
            .find(|node| node.has_tag_name("Constrain"))
            .unwrap();
        assert_eq!(constraint.attribute("Type"), Some(kind));
        assert_eq!(
            constraint
                .attribute("Value")
                .unwrap()
                .parse::<f64>()
                .unwrap(),
            mm
        );
        assert_eq!(constraint.attribute("First"), Some("-1"));
        assert_eq!(constraint.attribute("Second"), Some("1"));
    }
}

#[test]
fn parametric_orientation_and_binary_relations_require_distinct_geometry() {
    let point = || Operand::Entity(design::entity_id("point"));
    let line = || Operand::Entity(design::entity_id("line"));
    let circle = || Operand::Entity(design::entity_id("Profile-0"));
    let x = || Operand::Frame(PrincipalEntity::XAxis);
    let y = || Operand::Frame(PrincipalEntity::YAxis);
    for relation in [
        SketchRelation::Horizontal { a: y(), b: None },
        SketchRelation::Vertical { a: x(), b: None },
        SketchRelation::Horizontal {
            a: point(),
            b: Some(point()),
        },
        SketchRelation::Vertical {
            a: point(),
            b: Some(point()),
        },
        SketchRelation::Coincident {
            a: point(),
            b: point(),
        },
        SketchRelation::Parallel {
            a: line(),
            b: line(),
        },
        SketchRelation::Perpendicular {
            a: line(),
            b: line(),
        },
        SketchRelation::Parallel { a: x(), b: y() },
        SketchRelation::Perpendicular { a: y(), b: x() },
        SketchRelation::Equal {
            members: vec![line(), line()],
        },
        SketchRelation::Tangent {
            a: circle(),
            b: circle(),
            contact: None,
        },
    ] {
        let mut ir = single_profile();
        design::push_constraint(&mut ir, "Profile", "relation", relation);
        expect_history_without_last_relation(&ir);
    }
    let mut ir = single_profile();
    design::push_constraint(
        &mut ir,
        "Profile",
        "parallel",
        SketchRelation::Parallel { a: line(), b: x() },
    );
    encoded(&ir);
}

#[test]
fn a_parameter_keeps_its_formula_without_its_tolerance_and_display() {
    let edits: [fn(&mut DesignParameter); 4] = [
        |parameter| parameter.tolerance = Some(Tolerance::Basic),
        |parameter| parameter.display = Some(DimensionDisplay::Diameter),
        |parameter| parameter.native_options.extend(unread_option()),
        |parameter| parameter.unit = Some(Unit::from(UnitSymbol::Kg)),
    ];
    let base = authored_design(false);
    let content = cell_content(&encoded(&base), "p_1");
    let code = crate::loss::FreecadLossCode::WriterRecordOmitted
        .note("")
        .code;
    let charged = |ir: &cadmpeg_ir::CadIr| {
        let id = ir.design.parameters[0].id.as_str();
        let plan = FcstdCodec.plan(EncodeInput::new(ir, None)).unwrap();
        assert!(losses_of(plan.report(), "writer.history-omitted").is_empty());
        let losses = plan.report().losses.iter();
        losses
            .filter(|loss| loss.code == code && loss.message.contains(id))
            .map(|loss| loss.message.clone())
            .collect::<Vec<_>>()
    };
    for (index, edit) in edits.into_iter().enumerate() {
        let mut ir = base.clone();
        edit(&mut ir.design.parameters[0]);
        assert_ne!(charged(&ir), charged(&base), "edit {index}");
        assert_eq!(cell_content(&encoded(&ir), "p_1"), content, "edit {index}");
    }
}

#[test]
fn bodies_are_written_without_a_history_of_unstated_scope() {
    let mut ir = design::cube();
    assert!(!ir.geometry.bodies.is_empty());
    encoded(&ir);
    ir.design.scopes[0].unstated = Some(cadmpeg_ir::topology::Unstated::Members);
    expect_bodies_without_history(&ir);
}

#[test]
fn parametric_unread_support_reports_the_assumed_xy_plane() {
    let mut ir = single_profile();
    let has_assumption = |ir: &cadmpeg_ir::CadIr| {
        let plan = FcstdCodec.plan(EncodeInput::new(ir, None)).unwrap();
        plan.report().losses.iter().any(|note| {
            note.code.namespace() == "fcstd"
                && note.code.local_code() == "writer.plane-assumed"
                && note.message.contains(ir.design.sketches[0].id.as_str())
        })
    };
    assert!(!has_assumption(&ir));
    let SketchPlane::Placed(plane) = &mut ir.design.sketches[0].plane else {
        panic!("unexpected branch")
    };
    plane.inputs.push(ConstructionInput {
        role: None,
        reference: Some(InputReference::Picks(Selection {
            at: Anchor::Input,
            picks: Picks::Unread,
            native: None,
        })),
        value: None,
        reversed: None,
    });
    assert!(has_assumption(&ir));
    let SketchPlane::Placed(plane) = &mut ir.design.sketches[0].plane else {
        panic!("unexpected branch")
    };
    plane.resolved = Some(frame_at_z(1.0));
    expect_bodies_without_history(&ir);
}

#[test]
fn an_infinite_line_is_a_construction_segment_with_a_reported_length() {
    let mut ir = single_profile();
    ir.design.sketch_entities.push(design::entity(
        &ir.design.sketches[0].id.clone(),
        "axis",
        PlanarCurve::InfiniteLine {
            through: design::point(3.0, 4.0),
            direction: UnitVector2::new([0.6, 0.8]).unwrap(),
        },
    ));
    let plan = FcstdCodec.plan(EncodeInput::new(&ir, None)).unwrap();
    assert!(plan.report().losses.iter().any(|note| {
        note.code.local_code() == "writer.line-length-assumed"
            && note.message.contains(design::entity_id("axis").as_str())
    }));
    let decoded = FcstdCodec
        .decode(
            &mut Cursor::new(encoded(&ir)),
            &DecodeOptions {
                demand: DecodeDepth::Design.into(),
                ..DecodeOptions::default()
            },
        )
        .unwrap();
    let segment = decoded
        .ir()
        .design
        .sketch_entities
        .iter()
        .find_map(|entity| {
            let EntityDefinition::Free(PlanarCurve::Line { start, end }) = &entity.definition
            else {
                return None;
            };
            let (start, end) = (start.get(), end.get());
            (entity.construction == Some(true) && start.v != end.v).then_some((start, end))
        });
    let (start, end) = segment.expect("a construction line");
    assert!((start.u + end.u - 6.0).abs() < 1.0e-12 && (start.v + end.v - 8.0).abs() < 1.0e-12);
    let across = (end.u - start.u) * 0.8 - (end.v - start.v) * 0.6;
    assert!(across.abs() < 1.0e-12 && end.u > start.u);
}

#[test]
fn parametric_labels_and_partial_records_are_accounted_for() {
    let mut ir = authored_design(false);
    ir.design.sketches[0].name = Some("Base & outline".into());
    design::feature(&mut ir, "Pad").name = Some("Main pad".into());
    design::feature(&mut ir, "Parameters").name = Some("Dimensions".into());
    ir.design.parameters[0].comment = Some("Nominal height".into());
    ir.design.parameters[0].decimals = Some(2);
    let body = parametric_plan(&ir).unwrap();
    let ArenaCoverage::Declared(coverage) = body.coverage else {
        panic!("partial design coverage")
    };
    for arena in [
        coverage.design.parameters,
        coverage.design.features,
        coverage.design.sketches,
        coverage.design.spreadsheets,
    ] {
        assert_eq!(arena, ArenaDisposition::Reported);
    }
    for id in [
        ir.design.parameters[0].id.as_str(),
        ir.design.sketches[0].owner.as_str(),
    ] {
        assert!(body
            .losses
            .iter()
            .any(|note| note.code.local_code() == "writer.record-omitted"
                && note.message.contains(id)));
    }
    let xml = xml_text(&body.bytes);
    let doc = roxmltree::Document::parse(&xml).unwrap();
    for (object, text) in [
        ("Parameters", "Dimensions"),
        ("Sketch", "Base & outline"),
        ("Pad", "Main pad"),
        ("Sketch001", "Sketch001"),
        ("Pocket", "Pocket"),
    ] {
        let label = doc
            .descendants()
            .find(|n| {
                n.has_tag_name("Property")
                    && n.attribute("name") == Some("Label")
                    && object_name(*n) == Some(object)
            })
            .unwrap();
        assert_eq!(
            label.first_element_child().unwrap().attribute("value"),
            Some(text)
        );
    }
}
