// SPDX-License-Identifier: Apache-2.0

#[cfg(feature = "step")]
use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};

use cadmpeg_core::decode::DecodeDepth;
use cadmpeg_core::json;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeInput, Encoder};
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::design::configuration::{DesignConfiguration, Overrides, ParameterOverride};
use cadmpeg_ir::design::construction::{
    ConstructionInput, InputReference, InputRole, Relation, Subject,
};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::dimension::{ParameterRef, RefTarget};
#[cfg(feature = "step")]
use cadmpeg_ir::design::evaluation::{CurrentState, EvaluationStatus};
use cadmpeg_ir::design::expr::{AddOp, Expression, MulOp, Neutral, Node};
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::ConfigurationId;
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::ops::sketch::SketchPlane;
use cadmpeg_ir::design::parameter::{ParameterDefinition, ParameterValue};
#[cfg(feature = "step")]
use cadmpeg_ir::design::refs::Position;
use cadmpeg_ir::design::selection::{PickTarget, PrincipalEntity};
use cadmpeg_ir::design::units::{Unit, UnitFactor, UnitSymbol};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::analytic::{LineCurve, PlaneSurface};
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::{FiniteReal, NonNegativeReal};
use cadmpeg_ir::topology::ParameterInterval;
use cadmpeg_ir::units::{FinitePoint3, UnitVector3};
use cadmpeg_test_support::design;

fn scaled(p: FinitePoint3) -> FinitePoint3 {
    let p = p.get();
    FinitePoint3::new(Point3::new(p.x * 2.0, p.y, p.z * 4.5)).unwrap()
}

fn rectangle_ir() -> CadIr {
    let source = json!({
        "format":"solidcraft/87", "name":"Rectangle", "units":"mm",
        "params":[{"name":"w","expr":"20 mm","unit":"mm","model":false},
                  {"name":"h","expr":"10 mm","unit":"mm","model":false},
                  {"name":"d","expr":"2 * w + 5 mm","unit":"mm","model":false}],
        "features":[
            {"id":1,"name":"Sketch","type":"sketch","plane":{"type":"origin","name":"XY"},
             "sketch":{"points":[{"id":"origin","pos":[0.0,0.0],"fixed":true},
                 {"id":"p1","pos":[0.0,0.0]}, {"id":"p2","pos":[20.0,0.0]},
                 {"id":"p3","pos":[20.0,10.0]}, {"id":"p4","pos":[0.0,10.0]}],
                 "curves":[{"id":"l1","type":"line","a":1,"b":2},
                     {"id":"l2","type":"line","a":2,"b":3},
                     {"id":"l3","type":"line","a":3,"b":4},
                     {"id":"l4","type":"line","a":4,"b":1}],
                 "constraints":[{"id":"k1","type":"coincident","p":0,"q":1},
                     {"id":"k2","type":"horizontal","l":0},{"id":"k3","type":"vertical","l":1},
                     {"id":"k4","type":"horizontal","l":2},{"id":"k5","type":"vertical","l":3},
                     {"id":"k6","type":"distance_x","p":1,"q":2,"value":20.0,"param":"w"},
                     {"id":"k7","type":"distance_y","p":2,"q":3,"value":10.0,"param":"h"}]}},
            {"id":2,"name":"Extrude1","type":"extrude","sketch":1,"profiles":{"type":"all"},
             "extent":{"distance":"d","direction":"positive"},"operation":"new_body"}
        ]
    });
    let decoded = cadmpeg_codec_solidcraft::SolidcraftCodec
        .decode(
            &mut Cursor::new(serde_json::to_vec(&source).unwrap()),
            &DecodeOptions {
                demand: DecodeDepth::Design.into(),
                ..DecodeOptions::default()
            },
        )
        .unwrap();
    let mut ir = decoded.into_parts().0;
    let mut cube = design::cube();
    for point in &mut cube.geometry.points {
        point.set_position(scaled(point.position()));
    }
    for (curve, edge) in cube
        .geometry
        .curves
        .iter_mut()
        .zip(&mut cube.geometry.edges)
    {
        let CurveGeometry::Solved(SolvedCurveGeometry::Line(line)) = &mut curve.geometry else {
            panic!("line")
        };
        let direction = line.direction();
        let axis = direction.as_raw();
        let length = if axis.x != 0.0 {
            20.0
        } else if axis.y != 0.0 {
            10.0
        } else {
            45.0
        };
        *line = LineCurve::new(scaled(line.origin()), direction);
        edge.set_param_range(Some(ParameterInterval::new([0.0, length]).unwrap()));
    }
    for surface in &mut cube.geometry.surfaces {
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)) = &mut surface.geometry
        else {
            panic!("plane")
        };
        *plane = PlaneSurface::new(scaled(plane.origin()), *plane.frame());
    }
    ir.geometry = cube.geometry;
    let scope = ir.design.scopes[0].definition.clone();
    cube.model.product_definitions[0].id = scope;
    ir.model = cube.model;
    ir.design.scopes[0].current[0].bodies = vec![ir.geometry.bodies[0].id.clone()];
    let SketchPlane::Placed(plane) = &mut ir.design.sketches[0].plane else {
        panic!("placed sketch")
    };
    plane.inputs = vec![ConstructionInput {
        role: Some(InputRole {
            subject: Subject::Whole,
            relation: Relation::Coincident,
        }),
        reference: Some(InputReference::Picks(design::picked(
            PickTarget::Principal {
                entity: PrincipalEntity::XyPlane,
                container: None,
            },
        ))),
        value: None,
        reversed: None,
    }];
    if plane.resolved.is_none() {
        plane.resolved = Some(design::frame(UnitVector3::Z_AXIS));
    }
    let depth = ir
        .design
        .parameters
        .iter()
        .find(|p| p.name.as_ref().is_some_and(|n| n.as_str() == "d"))
        .unwrap()
        .id
        .clone();
    let width = ir
        .design
        .parameters
        .iter()
        .find(|p| p.name.as_ref().is_some_and(|n| n.as_str() == "w"))
        .unwrap()
        .id
        .clone();
    let number = |value, unit: Option<UnitSymbol>| Node::Number {
        value: NonNegativeReal::new(value).unwrap(),
        unit: Unit(
            unit.into_iter()
                .map(|symbol| UnitFactor {
                    symbol,
                    power: std::num::NonZeroI8::new(1).unwrap(),
                })
                .collect(),
        ),
    };
    let reference = Node::Reference(ParameterRef {
        target: RefTarget::Parameter(width),
        through: None,
    });
    let expression = Node::add(
        Node::mul(number(2.0, None::<UnitSymbol>), MulOp::Multiply, reference),
        AddOp::Add,
        number(5.0, Some(UnitSymbol::Mm)),
    );
    ir.design
        .parameters
        .iter_mut()
        .find(|p| p.id == depth)
        .unwrap()
        .definition = ParameterDefinition::Expression(Expression::Neutral(Neutral(expression)));
    let FeatureOperation::Extrude(extrude) = &mut ir.design.features[1].definition.operation else {
        panic!("extrude")
    };
    let Some(Span::Between { end, .. }) = &mut extrude.span else {
        panic!("span")
    };
    **end = Limit::Amount(Dimension::Parameter(depth));
    ir.source = None;
    ir
}

fn fixture() -> Vec<u8> {
    let ir = rectangle_ir();
    let mut bytes = Vec::new();
    cadmpeg_codec_f3d::F3dCodec
        .plan(EncodeInput::new(&ir, None))
        .unwrap()
        .write_to(&mut bytes)
        .unwrap();
    bytes
}

#[test]
fn f3d_parametric_extrude_converts_to_solidcraft_v87() {
    let decoded = cadmpeg_codec_f3d::F3dCodec
        .decode(
            &mut Cursor::new(fixture()),
            &DecodeOptions {
                demand: DecodeDepth::Design.into(),
                ..DecodeOptions::default()
            },
        )
        .unwrap();
    assert_eq!(decoded.ir().geometry.bodies.len(), 1);
    for target in ["solidcraft:json-v87", "solidcraft:container-1-v87"] {
        let mut bytes = Vec::new();
        cadmpeg_codec_solidcraft::SolidcraftCodec
            .plan(EncodeInput::new(decoded.ir(), None).with_target(TargetRequest::Explicit(target)))
            .unwrap()
            .write_to(&mut bytes)
            .unwrap();
        let document = if target == "solidcraft:json-v87" {
            bytes
        } else {
            let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
            let mut document = Vec::new();
            zip.by_name("document.json")
                .unwrap()
                .read_to_end(&mut document)
                .unwrap();
            document
        };
        {
            let value: serde_json::Value =
                cadmpeg_core::serde_erase::json::from_slice(&document).unwrap();
            assert_eq!(value["format"], "solidcraft/87");
            let params = value["params"].as_array().unwrap();
            for name in ["w", "h", "d"] {
                assert!(params.iter().any(|p| p["name"] == name), "{value}");
            }
            assert!(
                params.iter().any(
                    |p| p["name"] == "d" && p["expr"].as_str().is_some_and(|e| e.contains('w'))
                ),
                "{value}"
            );
            let sketch = &value["features"][0]["sketch"];
            let constraints = sketch["constraints"].as_array().unwrap();
            assert!(
                sketch["points"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|p| p["fixed"] == true && p["pos"] == json!([0.0, 0.0])),
                "{value}"
            );
            for kind in ["horizontal", "vertical"] {
                assert_eq!(
                    constraints.iter().filter(|c| c["type"] == kind).count(),
                    2,
                    "{value}"
                );
            }
            assert!(
                constraints.iter().any(|c| c["type"] == "distance_x"
                    && (c["param"] == "w"
                        || params
                            .iter()
                            .any(|p| p["name"] == c["param"] && p["expr"] == "w"))),
                "{value}"
            );
            assert!(
                constraints
                    .iter()
                    .any(|c| c["type"] == "distance_y" && c["param"] == "h"),
                "{value}"
            );
            assert_eq!(value["features"][1]["extent"]["distance"], "d");
        }
    }
}

#[test]
#[ignore = "emits a fixture when requested by the SolidCraft verifier"]
fn emit_public_f3d_vertical_slice() {
    std::fs::write(
        std::env::var_os("CADMPEG_F3D_SLICE_OUT").unwrap(),
        fixture(),
    )
    .unwrap();
}

fn configuration_id(key: &str) -> ConfigurationId {
    ConfigurationId::try_from(format!("test:solidcraft-edit:configuration#{key}"))
        .unwrap_or_else(|error| panic!("configuration {key}: {error:?}"))
}

fn configuration(
    id: ConfigurationId,
    scope: &cadmpeg_ir::ids::ProductDefinitionId,
    name: &str,
) -> DesignConfiguration {
    DesignConfiguration {
        id,
        scope: scope.clone(),
        name: NonBlankString::new(name.to_owned()),
        position: None,
        parent: None,
        comment: None,
        overrides: Overrides::default(),
        active_arrangements: BTreeSet::new(),
        materials: Vec::new(),
        unstated: None,
        native_ref: None,
    }
}

fn millimeters(value: f64) -> Expression {
    Expression::Neutral(Neutral(Node::Number {
        value: NonNegativeReal::new(value).unwrap_or_else(|| panic!("{value} is not a length")),
        unit: Unit(vec![UnitFactor {
            symbol: UnitSymbol::Mm,
            power: std::num::NonZeroI8::new(1).unwrap(),
        }]),
    }))
}

fn parameter_named<'a>(
    ir: &'a CadIr,
    name: &str,
) -> &'a cadmpeg_ir::design::parameter::DesignParameter {
    ir.design
        .parameters
        .iter()
        .find(|parameter| {
            parameter
                .name
                .as_ref()
                .is_some_and(|stored| stored.as_str() == name)
        })
        .unwrap_or_else(|| panic!("parameter {name}"))
}

fn multi_config_ir() -> CadIr {
    let mut ir = rectangle_ir();
    let width = parameter_named(&ir, "w").id.clone();
    let scope = ir.design.scopes[0].definition.clone();
    let base = configuration_id("base");
    let mut wide = configuration(configuration_id("wide"), &scope, "Wide");
    wide.overrides.parameters.insert(
        width,
        ParameterOverride {
            expression: Some(millimeters(35.0)),
            value: Some(ParameterValue::Number(
                FiniteReal::new(35.0).unwrap_or_else(|| panic!("35 is not finite")),
            )),
        },
    );
    ir.design
        .configurations
        .push(configuration(base.clone(), &scope, "Base"));
    ir.design.configurations.push(wide);
    ir.design.scopes[0].active_configuration = Some(base);
    ir.finalize();
    ir
}

#[cfg(feature = "step")]
fn stale_geometry_ir() -> CadIr {
    let mut ir = design::cube();
    let body = ir.geometry.bodies[0].id.clone();
    let timeline = ir.design.containers[0].id().clone();
    ir.design.scopes[0].current = vec![CurrentState {
        at: Position::Start(timeline),
        bodies: vec![body],
        poses: BTreeMap::new(),
        status: EvaluationStatus::Current,
        native_ref: None,
    }];
    let scope = ir.design.scopes[0].definition.clone();
    let base = configuration_id("base");
    ir.design
        .configurations
        .push(configuration(base.clone(), &scope, "Base"));
    ir.design.configurations.push(configuration(
        configuration_id("config-b"),
        &scope,
        "ConfigB",
    ));
    ir.design.scopes[0].active_configuration = Some(base);
    ir.source = None;
    ir.finalize();
    ir
}

#[cfg(feature = "step")]
fn freeze_ir() -> CadIr {
    use cadmpeg_ir::design::evaluation::{Evaluation, StateBase, StateContent, StateDelta};
    use cadmpeg_ir::design::expr::{ExpressionDialect, ExpressionToken};
    use cadmpeg_ir::design::feature::Driver;
    use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
    use cadmpeg_ir::design::options::{Boolean, BooleanOp, NativeOptions, Targets};
    use cadmpeg_ir::design::refs::{EntityRef, Evaluated};
    use cadmpeg_ir::design::selection::{Anchor, Members, Picked, Picks, Selection};

    let source = json!({
        "format": "solidcraft/87",
        "name": "Block",
        "units": "mm",
        "params": [{"name": "r", "expr": "2 mm", "unit": "mm", "model": false}],
        "features": [
            {"id": 1, "name": "Base", "type": "box", "corner": [0, 0, 0], "length": "20 mm", "width": "10 mm", "height": "5 mm", "operation": "new_body"},
            {"id": 2, "name": "Sketch", "type": "sketch", "plane": {"type": "custom", "plane": {"origin": [0, 0, 5], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}, "sketch": {"points": [{"id": "origin", "pos": [0, 0], "fixed": true}, {"id": "center", "pos": [10, 5], "fixed": true}], "curves": [{"id": "circle", "type": "circle", "c": 1, "r": 2.0}], "constraints": [{"id": "radius", "type": "radius", "c": 0, "value": 2.0, "param": "r"}]}},
            {"id": 3, "name": "Extrude", "type": "extrude", "sketch": 2, "profiles": {"type": "all"}, "extent": {"distance": "5 mm", "direction": "negative"}, "operation": "cut"}
        ],
        "appearances": {"bodies": {}}
    });
    let mut ir = cadmpeg_codec_solidcraft::SolidcraftCodec
        .decode(
            &mut Cursor::new(serde_json::to_vec(&source).unwrap()),
            &DecodeOptions {
                demand: DecodeDepth::Design.into(),
                ..DecodeOptions::default()
            },
        )
        .unwrap()
        .into_parts()
        .0;
    ir.source = None;
    let corners = [
        [0., 0., 0.],
        [20., 0., 0.],
        [20., 10., 0.],
        [0., 10., 0.],
        [0., 0., 5.],
        [20., 0., 5.],
        [20., 10., 5.],
        [0., 10., 5.],
    ];
    let faces = cadmpeg_test_support::polyhedron::box_faces([0, 1, 2, 3, 4, 5, 6, 7]);
    let refs: Vec<_> = faces.iter().map(<[usize; 4]>::as_slice).collect();
    ir.geometry = cadmpeg_test_support::polyhedron::polyhedron(&corners, &refs)
        .unwrap()
        .geometry;
    let body = ir.geometry.bodies[0].id.clone();
    ir.model.product_definitions[0].bodies = vec![body.clone()];
    ir.design.features[0].definition.operation = FeatureOperation::Native {
        kind: cadmpeg_ir::codec_name!("solidcraft:unsupported"),
        marker: None,
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    };
    let FeatureOperation::Extrude(extrude) = &mut ir.design.features[2].definition.operation else {
        panic!("extrude");
    };
    extrude.output.boolean = Some(Boolean::Apply {
        op: BooleanOp::Cut,
        targets: Some(Targets::Selected(Selection {
            at: Anchor::Input,
            picks: Picks::Named(
                Members::new(vec![Picked {
                    target: PickTarget::Native { within: None },
                    context: None,
                    native: None,
                    domain: None,
                    witness: None,
                    resolved: Some(vec![EntityRef::Body(body)]),
                    resolution: None,
                }])
                .unwrap(),
            ),
            native: None,
        })),
    });
    ir.design.evaluations = vec![Evaluation {
        id: "synthetic:test:evaluation#boundary".try_into().unwrap(),
        scope: ir.design.scopes[0].definition.clone(),
        configuration: None,
        of: Evaluated::State(Position::After(cadmpeg_ir::design::refs::Member::Feature(
            ir.design.features[0].id.clone(),
        ))),
        status: EvaluationStatus::Current,
        content: Some(StateContent {
            base: StateBase::Empty,
            delta: StateDelta {
                records: ir.geometry.clone(),
                ..Default::default()
            },
        }),
        native_ref: None,
    }];
    ir.design.scopes[0].current.clear();

    let outside_id = FeatureId::compose(
        &cadmpeg_ir::identity_namespace!("solidcraft", "design", "feature"),
        cadmpeg_ir::identity_key!("outside"),
    );
    let mut outside = ir.design.features[0].clone();
    outside.id = outside_id.clone();
    outside.name = Some("Outside".to_owned());
    outside.driven_by = None;
    outside.placement = None;
    outside.native_ref = None;
    outside.suppressed = None;
    outside.component = None;
    outside.unstated = None;
    if let FeatureOperation::Native {
        native_options,
        source_settings,
        ..
    } = &mut outside.definition.operation
    {
        native_options.clear();
        source_settings.clear();
    }
    ir.design.features.push(outside);

    let w_id = ParameterId::compose(
        &cadmpeg_ir::identity_namespace!("solidcraft", "design", "parameter"),
        cadmpeg_ir::identity_key!("w"),
    );
    let d_id = ParameterId::compose(
        &cadmpeg_ir::identity_namespace!("solidcraft", "design", "parameter"),
        cadmpeg_ir::identity_key!("d"),
    );
    let mut width = ir.design.parameters[0].clone();
    width.id = w_id.clone();
    width.name = NonBlankString::new("w");
    width.owner = None;
    width.definition = ParameterDefinition::Expression(Expression::Source {
        dialect: ExpressionDialect::Native(NonBlankString::new("solidcraft").unwrap()),
        tokens: vec![ExpressionToken::Text("20 mm".to_owned())],
        unplaced: Vec::new(),
    });
    let mut depth = width.clone();
    depth.id = d_id.clone();
    depth.name = NonBlankString::new("d");
    depth.definition = ParameterDefinition::Expression(Expression::Source {
        dialect: ExpressionDialect::Native(NonBlankString::new("solidcraft").unwrap()),
        tokens: vec![
            ExpressionToken::Text("2 * ".to_owned()),
            ExpressionToken::Reference(ParameterRef {
                target: RefTarget::Parameter(w_id),
                through: None,
            }),
            ExpressionToken::Text(" + 5 mm".to_owned()),
        ],
        unplaced: Vec::new(),
    });
    ir.design.parameters.push(width);
    ir.design.parameters.push(depth);
    let FeatureOperation::Native { native_options, .. } =
        &mut ir.design.features[0].definition.operation
    else {
        panic!("base");
    };
    native_options.insert(
        cadmpeg_ir::codec_name!("solidcraft:depth"),
        cadmpeg_ir::design::options::NativeOption::Length(Dimension::Parameter(d_id)),
    );
    ir.design.features[0].driven_by = Some(Driver::Feature(outside_id));
    ir.finalize();
    ir
}

#[cfg(feature = "step")]
fn feature_text(ir: &CadIr, name: &str) -> String {
    ir.design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some(name))
        .unwrap_or_else(|| panic!("feature {name}"))
        .id
        .as_str()
        .to_owned()
}

fn cadmpeg() -> assert_cmd::Command {
    crate::binary_support::cadmpeg()
}

fn write_bytes(name: &str, bytes: &[u8]) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(name);
    std::fs::write(&path, bytes).unwrap();
    (dir, path)
}

fn write_ir(name: &str, ir: &CadIr) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = crate::support::fixture(dir.path(), name, ir);
    (dir, path)
}

fn stdout_text(asserted: &assert_cmd::assert::Assert) -> String {
    String::from_utf8(asserted.get_output().stdout.clone()).unwrap()
}

fn json_stdout(asserted: &assert_cmd::assert::Assert) -> serde_json::Value {
    cadmpeg_core::serde_erase::json::from_slice(&asserted.get_output().stdout).unwrap()
}

fn table(stdout: &str) -> (Vec<&str>, Vec<Vec<&str>>) {
    let mut lines = stdout.lines().filter(|line| !line.is_empty());
    let header = lines
        .next()
        .unwrap_or_else(|| panic!("table header in {stdout}"))
        .split('\t')
        .collect();
    let rows = lines.map(|line| line.split('\t').collect()).collect();
    (header, rows)
}

fn column<'a>(header: &[&str], row: &[&'a str], name: &str) -> &'a str {
    let index = header
        .iter()
        .position(|cell| *cell == name)
        .unwrap_or_else(|| panic!("column {name}"));
    row[index]
}

fn row_named<'a>(header: &[&str], rows: &'a [Vec<&'a str>], name: &str) -> &'a [&'a str] {
    rows.iter()
        .find(|row| column(header, row, "name") == name)
        .unwrap_or_else(|| panic!("row {name}"))
}

fn query(dir: &Path, args: &[&str]) -> String {
    stdout_text(&cadmpeg().current_dir(dir).args(args).assert().success())
}

fn entry<'a>(entries: &'a serde_json::Value, field: &str, id: &str) -> &'a serde_json::Value {
    entries
        .as_array()
        .unwrap_or_else(|| panic!("{field} is an array"))
        .iter()
        .find(|entry| entry[field].as_str() == Some(id))
        .unwrap_or_else(|| panic!("no {field} {id} in {entries}"))
}

fn number(value: &serde_json::Value) -> f64 {
    value
        .as_f64()
        .unwrap_or_else(|| panic!("a JSON number, got {value}"))
}

fn assert_cached(value: &serde_json::Value, expected: f64) {
    assert_eq!(number(&value["value"]), expected);
}

#[cfg(any(feature = "step", feature = "usd"))]
fn refuse_parameter_edit(output: &str) {
    let (dir, _) = write_bytes("source.f3d", &fixture());
    let asserted = cadmpeg()
        .current_dir(dir.path())
        .args([
            "edit",
            "source.f3d",
            "--set",
            "w=30mm",
            "-o",
            output,
            "--report",
            "-",
        ])
        .assert()
        .code(1);
    assert_eq!(
        json_stdout(&asserted)["refusal"]["code"],
        "edit_requires_history"
    );
    assert!(!dir.path().join(output).exists());
}

#[test]
fn query_params_reports_the_rectangle_parameters() {
    let (dir, _) = write_bytes("source.f3d", &fixture());
    let stdout = query(dir.path(), &["query", "params", "source.f3d"]);
    let (header, rows) = table(&stdout);
    let depth = row_named(&header, &rows, "d");
    assert_eq!(column(&header, depth, "expression"), "2 * w + 5[mm]");
    assert_eq!(
        column(&header, row_named(&header, &rows, "w"), "value"),
        "20"
    );
    assert_eq!(
        column(&header, row_named(&header, &rows, "h"), "value"),
        "10"
    );
    assert_eq!(column(&header, depth, "value"), "45");
}

#[test]
fn query_dependents_reports_the_driven_depth_and_features() {
    let (dir, _) = write_bytes("source.f3d", &fixture());
    let stdout = query(
        dir.path(),
        &["query", "dependents", "source.f3d", "--parameter", "w"],
    );
    let (header, rows) = table(&stdout);
    assert!(
        rows.iter().any(|row| {
            column(&header, row, "kind") == "parameter" && column(&header, row, "name") == "d"
        }),
        "{stdout}"
    );
    let features: Vec<_> = rows
        .iter()
        .filter(|row| column(&header, row, "kind") == "feature")
        .map(|row| column(&header, row, "name"))
        .collect();
    assert!(features.contains(&"Sketch"), "{features:?}");
    assert!(features.contains(&"Extrude1"), "{features:?}");
}

#[test]
fn convert_dry_run_reports_every_feature_editable() {
    let (dir, _) = write_bytes("source.f3d", &fixture());
    let asserted = cadmpeg()
        .current_dir(dir.path())
        .args([
            "convert",
            "source.f3d",
            "--to",
            "solidcraft",
            "-o",
            "planned.solidcraft",
            "--dry-run",
            "--report",
            "-",
        ])
        .assert()
        .success();
    assert!(dir.path().read_dir().unwrap().all(|entry| {
        entry
            .unwrap()
            .path()
            .extension()
            .and_then(|extension| extension.to_str())
            != Some("sc")
    }));
    let lowering = cadmpeg()
        .current_dir(dir.path())
        .args(["query", "lowering", "-"])
        .write_stdin(asserted.get_output().stdout.clone())
        .assert()
        .success();
    let stdout = stdout_text(&lowering);
    let (header, rows) = table(&stdout);
    assert_eq!(
        header,
        [
            "source_feature",
            "source_name",
            "source_operation",
            "outcome",
            "target_features"
        ]
    );
    assert!(!rows.is_empty());
    assert!(
        rows.iter()
            .all(|row| column(&header, row, "outcome") == "editable"),
        "{stdout}"
    );
    assert!(!stdout.contains("trigger_feature"), "{stdout}");
}

#[cfg(feature = "step")]
#[test]
fn edit_to_step_refuses_a_parameter_edit() {
    refuse_parameter_edit("out.step");
}

#[cfg(feature = "usd")]
#[test]
fn edit_to_usd_refuses_a_parameter_edit() {
    refuse_parameter_edit("out.usd");
}

#[test]
fn edit_set_writes_the_recomputed_solidcraft_parameters() {
    let (dir, _) = write_bytes("source.f3d", &fixture());
    let params = query(dir.path(), &["query", "params", "source.f3d"]);
    let (header, rows) = table(&params);
    let width_id = column(&header, row_named(&header, &rows, "w"), "id").to_owned();
    let depth_id = column(&header, row_named(&header, &rows, "d"), "id").to_owned();
    let dependents = query(
        dir.path(),
        &["query", "dependents", "source.f3d", "--parameter", "w"],
    );
    let (dependent_header, dependent_rows) = table(&dependents);
    let feature_ids: Vec<String> = dependent_rows
        .iter()
        .filter(|row| column(&dependent_header, row, "kind") == "feature")
        .map(|row| column(&dependent_header, row, "id").to_owned())
        .collect();
    assert!(feature_ids.len() >= 2, "{dependents}");
    let output = dir.path().join("edited.sc");
    let asserted = cadmpeg()
        .current_dir(dir.path())
        .args([
            "edit",
            "source.f3d",
            "--set",
            "w=30mm",
            "-o",
            "edited.sc",
            "--report",
            "-",
        ])
        .assert()
        .success();
    let value = json_stdout(&asserted);
    assert_eq!(value["command"], "edit");
    assert_eq!(value["status"], "ok");
    let applied = entry(&value["edit"]["applied_edits"], "parameter", &width_id);
    assert_cached(&applied["old_value"], 20.0);
    assert_eq!(number(&applied["new_value"]["value"]), 30.0);
    let driven = entry(
        &value["edit"]["recomputed_parameters"],
        "parameter",
        &depth_id,
    );
    assert_cached(&driven["old_value"], 45.0);
    assert_cached(&driven["new_value"], 65.0);
    assert_eq!(value["edit"]["cleared_parameters"], json!([]));
    let affected = value["edit"]["affected_features"]
        .as_array()
        .expect("affected_features");
    for id in &feature_ids {
        assert!(
            affected.iter().any(|item| item["id"].as_str() == Some(id)),
            "{affected:?} missing {id}"
        );
    }
    let states = value["edit"]["invalidated_states"]
        .as_array()
        .expect("invalidated_states");
    assert!(
        states.iter().any(|state| state["new_status"] == "stale"),
        "{states:?}"
    );
    assert!(output.is_file());
    let written = query(dir.path(), &["query", "params", "edited.sc"]);
    let (header, rows) = table(&written);
    assert_eq!(
        column(&header, row_named(&header, &rows, "w"), "value"),
        "30"
    );
    assert_eq!(
        column(&header, row_named(&header, &rows, "d"), "value"),
        "65"
    );
}

#[test]
fn edit_config_writes_the_wide_override() {
    let (dir, _) = write_ir("multi_config.cadir.json", &multi_config_ir());
    let output = dir.path().join("switched.sc");
    let asserted = cadmpeg()
        .current_dir(dir.path())
        .args([
            "edit",
            "multi_config.cadir.json",
            "--config",
            "Wide",
            "-o",
            "switched.sc",
            "--report",
            "-",
        ])
        .assert()
        .success();
    let value = json_stdout(&asserted);
    assert_eq!(value["command"], "edit");
    assert_eq!(value["status"], "ok");
    assert!(output.is_file());
    let written = query(dir.path(), &["query", "params", "switched.sc"]);
    let (header, rows) = table(&written);
    assert_eq!(
        column(&header, row_named(&header, &rows, "w"), "value"),
        "35"
    );
    assert_eq!(
        column(&header, row_named(&header, &rows, "d"), "value"),
        "75"
    );
}

#[cfg(feature = "step")]
#[test]
fn convert_dry_run_reports_a_partial_freeze_boundary() {
    let ir = freeze_ir();
    let base = feature_text(&ir, "Base");
    let sketch = feature_text(&ir, "Sketch");
    let extrude = feature_text(&ir, "Extrude");
    let outside = feature_text(&ir, "Outside");
    let mut severed = [
        parameter_named(&ir, "w").id.as_str().to_owned(),
        parameter_named(&ir, "d").id.as_str().to_owned(),
    ];
    severed.sort();
    let (dir, _) = write_ir("freeze.cadir.json", &ir);
    let asserted = cadmpeg()
        .current_dir(dir.path())
        .args([
            "convert",
            "freeze.cadir.json",
            "--to",
            "solidcraft",
            "-o",
            "planned.solidcraft",
            "--dry-run",
            "--report",
            "-",
        ])
        .assert()
        .success();
    let lowering = cadmpeg()
        .current_dir(dir.path())
        .args(["query", "lowering", "-", "--json"])
        .write_stdin(asserted.get_output().stdout.clone())
        .assert()
        .success();
    let value = json_stdout(&lowering);
    assert_eq!(value["command"], "query");
    assert_eq!(value["status"], "ok");
    assert_eq!(value["view"], "lowering");
    let payload = &value["payload"];
    assert_eq!(payload["dry_run"], true);
    assert_eq!(payload["counts"]["frozen"], 1);
    assert_eq!(payload["counts"]["editable"], 2);
    assert_eq!(payload["counts"]["freeze_boundaries"], 1);
    assert_eq!(payload["features"][0]["outcome"], "frozen");
    assert_eq!(payload["features"][0]["source_feature"], base);
    assert_eq!(payload["features"][1]["outcome"], "editable");
    assert_eq!(payload["features"][1]["source_feature"], sketch);
    assert_eq!(payload["features"][2]["outcome"], "editable");
    assert_eq!(payload["features"][2]["source_feature"], extrude);
    let boundary = &payload["freeze_boundaries"][0];
    assert_eq!(boundary["trigger_feature"], base);
    assert_eq!(boundary["frozen_features"], json!([base]));
    assert_eq!(boundary["severed_parameters"], json!(severed));
    assert_eq!(boundary["severed_features"], json!([outside]));
    assert_eq!(
        boundary["live_downstream_features"],
        json!([sketch, extrude])
    );
}

#[cfg(feature = "step")]
#[test]
fn edit_config_refuses_a_stale_geometry_only_import() {
    let (dir, _) = write_ir("stale_geom_only.cadir.json", &stale_geometry_ir());
    let output = dir.path().join("out.sc");
    let asserted = cadmpeg()
        .current_dir(dir.path())
        .args([
            "edit",
            "stale_geom_only.cadir.json",
            "--config",
            "ConfigB",
            "-o",
            "out.sc",
            "--report",
            "-",
        ])
        .assert()
        .code(1);
    let stderr = String::from_utf8_lossy(&asserted.get_output().stderr);
    assert!(stderr.contains("export:evaluation.stale"), "{stderr}");
    assert_eq!(
        json_stdout(&asserted)["refusal"]["code"],
        "strict_export_rejected"
    );
    assert!(!output.exists());
}

fn member_names(bytes: &[u8]) -> Vec<String> {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    (0..archive.len())
        .map(|index| {
            archive
                .by_index(index)
                .unwrap()
                .name()
                .unwrap()
                .into_owned()
        })
        .collect()
}

fn inject_cache(bytes: &[u8]) -> Vec<u8> {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut out = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let stored = || {
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored)
    };
    for index in 0..archive.len() {
        let mut file = archive.by_index(index).unwrap();
        let name = file.name().unwrap().into_owned();
        let mut data = Vec::new();
        file.read_to_end(&mut data).unwrap();
        out.start_file(name, stored()).unwrap();
        out.write_all(&data).unwrap();
    }
    out.start_file("cache/model.json", stored()).unwrap();
    out.write_all(br#"{"document":"stale"}"#).unwrap();
    out.finish().unwrap().into_inner()
}

fn rectangle_container() -> Vec<u8> {
    let decoded = cadmpeg_codec_f3d::F3dCodec
        .decode(
            &mut Cursor::new(fixture()),
            &DecodeOptions {
                demand: DecodeDepth::Design.into(),
                ..DecodeOptions::default()
            },
        )
        .unwrap();
    let mut bytes = Vec::new();
    cadmpeg_codec_solidcraft::SolidcraftCodec
        .plan(
            EncodeInput::new(decoded.ir(), None)
                .with_target(TargetRequest::Explicit("solidcraft:container-1-v87")),
        )
        .unwrap()
        .write_to(&mut bytes)
        .unwrap();
    inject_cache(&bytes)
}

#[test]
fn edit_set_rewrites_a_solidcraft_file() {
    let (dir, _) = write_bytes("source.f3d", &fixture());
    cadmpeg()
        .current_dir(dir.path())
        .args([
            "convert",
            "source.f3d",
            "--to",
            "solidcraft",
            "-o",
            "part.sc",
            "--force",
        ])
        .assert()
        .success();
    let part = dir.path().join("part.sc");
    let cached = inject_cache(&std::fs::read(&part).unwrap());
    std::fs::write(&part, &cached).unwrap();
    assert!(
        member_names(&cached)
            .iter()
            .any(|name| name.starts_with("cache/")),
        "the edited container starts with a model cache"
    );
    let params = query(dir.path(), &["query", "params", "part.sc"]);
    let (header, rows) = table(&params);
    let width_id = column(&header, row_named(&header, &rows, "w"), "id").to_owned();
    let depth_id = column(&header, row_named(&header, &rows, "d"), "id").to_owned();
    let dependents = query(
        dir.path(),
        &["query", "dependents", "part.sc", "--parameter", "w"],
    );
    let (dependent_header, dependent_rows) = table(&dependents);
    let feature_ids: Vec<String> = ["Sketch", "Extrude1"]
        .into_iter()
        .map(|name| {
            column(
                &dependent_header,
                dependent_rows
                    .iter()
                    .find(|row| {
                        column(&dependent_header, row, "kind") == "feature"
                            && column(&dependent_header, row, "name") == name
                    })
                    .unwrap_or_else(|| panic!("feature {name} in {dependents}")),
                "id",
            )
            .to_owned()
        })
        .collect();
    let output = dir.path().join("edited.sc");
    let asserted = cadmpeg()
        .current_dir(dir.path())
        .args([
            "edit",
            "part.sc",
            "--set",
            "w=30mm",
            "-o",
            "edited.sc",
            "--report",
            "-",
        ])
        .assert()
        .success();
    let value = json_stdout(&asserted);
    assert_eq!(value["command"], "edit");
    assert_eq!(value["status"], "ok");
    let applied = entry(&value["edit"]["applied_edits"], "parameter", &width_id);
    assert_cached(&applied["old_value"], 20.0);
    assert_eq!(number(&applied["new_value"]["value"]), 30.0);
    let driven = entry(
        &value["edit"]["recomputed_parameters"],
        "parameter",
        &depth_id,
    );
    assert_cached(&driven["old_value"], 45.0);
    assert_cached(&driven["new_value"], 65.0);
    assert_eq!(value["edit"]["cleared_parameters"], json!([]));
    let affected = value["edit"]["affected_features"]
        .as_array()
        .expect("affected_features");
    for id in &feature_ids {
        assert!(
            affected.iter().any(|item| item["id"].as_str() == Some(id)),
            "{affected:?} missing {id}"
        );
    }
    let states = value["edit"]["invalidated_states"]
        .as_array()
        .expect("invalidated_states");
    assert!(
        states.iter().any(|state| state["new_status"] == "stale"),
        "{states:?}"
    );
    let edited = std::fs::read(&output).unwrap();
    assert!(
        member_names(&edited)
            .iter()
            .all(|name| !name.starts_with("cache/")),
        "{:?}",
        member_names(&edited)
    );
    let written = query(dir.path(), &["query", "params", "edited.sc"]);
    let (header, rows) = table(&written);
    assert_eq!(
        column(&header, row_named(&header, &rows, "w"), "value"),
        "30"
    );
    assert_eq!(
        column(&header, row_named(&header, &rows, "d"), "value"),
        "65"
    );
}

#[test]
#[ignore = "feeds scripts/verify-solidcraft-cli.py"]
fn emit_edit_reopen_fixtures() {
    std::fs::write(
        std::env::var_os("CADMPEG_F3D_SLICE_OUT").unwrap(),
        fixture(),
    )
    .unwrap();
    std::fs::write(
        std::env::var_os("CADMPEG_EDIT_REOPEN_CADIR_OUT").unwrap(),
        multi_config_ir().to_canonical_json().unwrap(),
    )
    .unwrap();
    std::fs::write(
        std::env::var_os("CADMPEG_EDIT_REOPEN_SC_OUT").unwrap(),
        rectangle_container(),
    )
    .unwrap();
}

const JOIN_ABSORBS_NEW_BODY: &[u8] =
    include_bytes!("../../../../corpus/f3d/join_absorbs_new_body.f3d");

/// The JSON document of a `solidcraft:json-v87` file.
fn json_design(path: &Path) -> serde_json::Value {
    cadmpeg_core::serde_erase::json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

fn design_feature<'a>(design: &'a serde_json::Value, name: &str) -> &'a serde_json::Value {
    design["features"]
        .as_array()
        .unwrap()
        .iter()
        .find(|feature| feature["name"] == name)
        .unwrap_or_else(|| panic!("feature {name} in {design}"))
}

fn design_parameter<'a>(design: &'a serde_json::Value, name: &str) -> &'a serde_json::Value {
    design["params"]
        .as_array()
        .unwrap()
        .iter()
        .find(|parameter| parameter["name"] == name)
        .unwrap_or_else(|| panic!("parameter {name} in {design}"))
}

/// Converts `source` in `dir` to `solidcraft:json-v87` as `plain.sc`, and
/// edits it with `set` to the same target as `edited.sc`.
fn convert_and_edit(dir: &Path, source: &str, set: &str) {
    cadmpeg()
        .current_dir(dir)
        .args([
            "convert",
            source,
            "--to",
            "solidcraft:json-v87",
            "-o",
            "plain.sc",
        ])
        .assert()
        .success();
    cadmpeg()
        .current_dir(dir)
        .args([
            "edit",
            source,
            "--set",
            set,
            "--to",
            "solidcraft:json-v87",
            "-o",
            "edited.sc",
        ])
        .assert()
        .success();
}

/// Extrude3 joins its profile into the bodies of Extrude2 and Extrude1, and
/// `d9` drives its distance. An edit of `d9` changes the distance and keeps
/// both target bodies.
#[test]
fn edit_of_a_join_distance_keeps_both_target_bodies() {
    let (dir, _) = write_bytes("join.f3d", JOIN_ABSORBS_NEW_BODY);
    convert_and_edit(dir.path(), "join.f3d", "d9=4mm");
    let plain = json_design(&dir.path().join("plain.sc"));
    let edited = json_design(&dir.path().join("edited.sc"));
    for design in [&plain, &edited] {
        let extrude = design_feature(design, "Extrude3");
        assert_eq!(extrude["operation"], "join");
        assert_eq!(extrude["targets"], json!(["Body2", "Body1"]));
        assert_eq!(extrude["extent"]["distance"], "d9");
    }
    assert_eq!(design_parameter(&plain, "d9")["expr"], "3 mm");
    assert_eq!(design_parameter(&edited, "d9")["expr"], "4 mm");
}

/// The rebuilt edit output has the volume of the plain conversion rebuilt
/// with `d9` set to the same value.
#[test]
#[ignore = "runs solidcraft-cli"]
fn edit_of_a_join_distance_rebuilds_as_a_hand_edit() {
    let (dir, _) = write_bytes("join.f3d", JOIN_ABSORBS_NEW_BODY);
    convert_and_edit(dir.path(), "join.f3d", "d9=4mm");
    let volume = |file: &str, args: &[&str]| {
        let report = dir.path().join(format!("{file}.json"));
        let status = std::process::Command::new("solidcraft-cli")
            .current_dir(dir.path())
            .args(["eval", file, "--quiet", "--json-out"])
            .arg(&report)
            .args(args)
            .status()
            .unwrap();
        assert!(status.success(), "solidcraft-cli eval {file}");
        number(&json_design(&report)["total"]["volume_mm3"])
    };
    let by_hand = volume("plain.sc", &["--param", "d9=4 mm"]);
    let edited = volume("edited.sc", &[]);
    assert!(
        (by_hand - edited).abs() <= 1e-6 * by_hand,
        "{edited} != {by_hand}"
    );
}

const BOUND_BOX: &[u8] = include_bytes!(
    "../../../../crates/cadmpeg-codec-solidcraft/tests/golden/fixtures/design-container-v57.sc"
);

/// The box length of the fixture is the expression `w`. The decode binds it
/// to `w`, and the generated file keeps the expression after an edit of `w`.
#[test]
fn edit_of_a_bound_box_length_writes_the_expression() {
    let (dir, _) = write_bytes("block.sc", BOUND_BOX);
    let dependents = query(
        dir.path(),
        &["query", "dependents", "block.sc", "--parameter", "w"],
    );
    let (header, rows) = table(&dependents);
    assert!(
        rows.iter()
            .any(|row| column(&header, row, "kind") == "feature"
                && column(&header, row, "name") == "Box1"),
        "{dependents}"
    );
    convert_and_edit(dir.path(), "block.sc", "w=30mm");
    for (file, expression) in [("plain.sc", "20 mm"), ("edited.sc", "30 mm")] {
        let design = json_design(&dir.path().join(file));
        assert_eq!(design_feature(&design, "Box1")["length"], "w", "{file}");
        assert_eq!(design_parameter(&design, "w")["expr"], expression, "{file}");
    }
}

/// A same-format write keeps each feature as the source stores it, and its
/// report lowers each feature to itself.
#[test]
fn a_same_format_write_reports_each_feature_editable() {
    let (dir, _) = write_bytes("block.sc", BOUND_BOX);
    for (args, report) in [
        (
            vec![
                "convert",
                "block.sc",
                "-o",
                "replayed.sc",
                "--report",
                "replayed.json",
            ],
            "replayed.json",
        ),
        (
            vec![
                "edit",
                "block.sc",
                "--set",
                "w=30mm",
                "-o",
                "patched.sc",
                "--report",
                "patched.json",
            ],
            "patched.json",
        ),
    ] {
        cadmpeg()
            .current_dir(dir.path())
            .args(&args)
            .assert()
            .success();
        let lowering = query(dir.path(), &["query", "lowering", report]);
        let (header, rows) = table(&lowering);
        let row = rows
            .iter()
            .find(|row| column(&header, row, "source_name") == "Box1")
            .unwrap_or_else(|| panic!("Box1 in {lowering}"));
        assert_eq!(column(&header, row, "outcome"), "editable", "{report}");
    }
}

/// The active configuration overrides `w` with its own expression, so a set
/// of `w` does not change the value the design evaluates. The edit refuses
/// and writes no file.
#[test]
fn edit_of_an_overridden_parameter_is_refused() {
    let mut ir = multi_config_ir();
    ir.design.scopes[0].active_configuration = Some(configuration_id("wide"));
    let (dir, _) = write_ir("wide.cadir.json", &ir);
    let asserted = cadmpeg()
        .current_dir(dir.path())
        .args([
            "edit",
            "wide.cadir.json",
            "--set",
            "w=30mm",
            "--to",
            "solidcraft",
            "-o",
            "edited.sc",
            "--report",
            "-",
        ])
        .assert()
        .code(1);
    let stderr = String::from_utf8_lossy(&asserted.get_output().stderr);
    assert!(
        stderr.contains("w is overridden by the active configuration Wide"),
        "{stderr}"
    );
    assert_eq!(json_stdout(&asserted)["refusal"]["code"], "edit_rejected");
    assert!(!dir.path().join("edited.sc").exists());
}
