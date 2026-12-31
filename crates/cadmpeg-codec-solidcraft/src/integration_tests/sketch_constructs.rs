// SPDX-License-Identifier: Apache-2.0
//! Live sketch offsets, patterns and annotation losses.

use crate::test_support::solidcraft_cli;
use std::f64::consts::PI;
use std::path::Path;
use std::process::Command;

use cadmpeg_core::json;
use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeError, EncodeInput, Encoder};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::expr::{parse, Expression, Neutral};
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::design::names::InstanceIndex;
use cadmpeg_ir::design::ops::shared::Spacing;
use cadmpeg_ir::design::ops::sketch::{
    DefiningRole, EntityDefinition, EntityForm, EntityRole, Operand, PlanarCurve, RadialMeasure,
    SketchOffset, SketchPattern, SketchPatternAxis, SketchPatternDirection, SketchPatternInstance,
    SketchPatternLayout, SketchRelation, SketchText,
};
use cadmpeg_ir::design::options::Boolean;
use cadmpeg_ir::design::parameter::{ParameterDefinition, ParameterValue};
use cadmpeg_ir::design::selection::{PickTarget, PrincipalEntity};
use cadmpeg_ir::design::units::{Quantity, ValueKind};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::report::Severity;
use cadmpeg_ir::scalar::UnitVector3;
use cadmpeg_ir::scalar::{Angle, Length};
use cadmpeg_ir::CadIr;
use cadmpeg_test_support::design;
use serde_json::Value;

use crate::SolidcraftEncoder;

fn model(curves: Vec<PlanarCurve>) -> CadIr {
    let mut ir = design::cube();
    design::push_sketch(
        &mut ir,
        "Sketch",
        design::frame(UnitVector3::Z_AXIS),
        curves,
    );
    design::push_extrusion(&mut ir, "Solid", "Sketch", Boolean::NewBody, 3.0);
    ir
}

fn id(i: usize) -> SketchEntityId {
    design::entity_id(&format!("Sketch-{i}"))
}

fn write(ir: &CadIr) -> Result<(Value, Vec<LossNote>), EncodeError> {
    let plan = SolidcraftEncoder::new().plan(
        EncodeInput::new(ir, None).with_target(TargetRequest::Explicit("solidcraft:json-v87")),
    )?;
    let losses = plan
        .report()
        .losses
        .iter()
        .filter(|note| {
            (note.code.namespace(), note.code.local_code()) != ("export", "arena.omitted")
        })
        .cloned()
        .collect();
    let mut bytes = Vec::new();
    plan.write_to(&mut bytes).unwrap();
    let document: Value = cadmpeg_core::serde_erase::json::from_slice(&bytes).unwrap();
    assert_eq!(document["format"], "solidcraft/87");
    assert_eq!(document["features"][0]["type"], "sketch");
    assert_eq!(document["features"][1]["type"], "extrude");
    Ok((document, losses))
}

fn eval_cli(name: &str, doc: &Value, edits: &[&str], check: impl Fn(&Value)) {
    let Some(cli) = solidcraft_cli() else {
        return;
    };
    let path = std::env::temp_dir().join(format!("sketch-{name}-{}.sc", std::process::id()));
    let saved = path.with_extension("json");
    std::fs::write(&path, serde_json::to_vec(doc).unwrap()).unwrap();
    let invoke = |action: &str, file: &Path, parameters: &[&str]| {
        let mut command = Command::new(&cli);
        command.arg(action).arg(file);
        for edit in parameters {
            command.arg("--param").arg(edit);
        }
        if action == "run" {
            command.arg("--save").arg(&saved);
        }
        let output = command.output().unwrap();
        assert!(
            output.status.success(),
            "{command:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let report: Value = cadmpeg_core::serde_erase::json::from_slice(&output.stdout).unwrap();
        if action == "eval" {
            for step in report["timeline"].as_array().unwrap() {
                assert!(step["error"].is_null(), "{step}");
                assert_eq!(step["rolled_back"], false);
            }
            assert_eq!(report["sketches"][0]["status"], "solved", "{report}");
            assert_eq!(report["sketches"][0]["wires_ok"], true);
        }
        check(&report);
    };
    invoke("eval", &path, edits);
    if !edits.is_empty() {
        invoke("run", &path, edits);
        let json: Value =
            cadmpeg_core::serde_erase::json::from_slice(&std::fs::read(&saved).unwrap()).unwrap();
        assert!(json.get("model_cache").is_none());
        invoke("eval", &saved, &[]);
        std::fs::remove_file(saved).unwrap();
    }
    std::fs::remove_file(path).unwrap();
}

const VOLUME_ERROR_MM3: f64 = 1.0e-7;
const POSITION_ERROR_MM: f64 = 1.0e-8;

fn volume(body: &Value, expected: f64) {
    assert!(body["closed"].as_bool().unwrap());
    assert!(
        (body["volume_mm3"].as_f64().unwrap() - expected).abs() < VOLUME_ERROR_MM3,
        "{body} expected {expected}"
    );
}

fn offset_model(rectangle: bool) -> CadIr {
    let curves = |d: f64| {
        if rectangle {
            design::polygon(&[
                [-d, -d],
                [40.0 + d, -d],
                [40.0 + d, 20.0 + d],
                [-d, 20.0 + d],
            ])
        } else {
            vec![design::circle([0.0, 0.0], 10.0 + d)]
        }
    };
    let mut geometry = curves(0.0);
    let n = geometry.len();
    geometry.extend(curves(2.0));
    let mut ir = model(geometry);
    for source in &mut ir.design.sketch_entities[..n] {
        source.construction = Some(true);
    }
    let Dimension::Parameter(d) = design::push_length::<Length>(&mut ir, "Sketch", "d", 2.0) else {
        panic!("unexpected branch")
    };
    design::push_constraint(
        &mut ir,
        "Sketch",
        "offset",
        SketchRelation::Offset(SketchOffset {
            pairs: (0..n).map(|i| [id(i), id(i + n)]).collect(),
            ..SketchOffset::new(Dimension::Negated(d))
        }),
    );
    ir
}

#[test]
fn circle_and_rectangle_offsets_drive_the_extrusion_after_reopen() {
    for (rect, name, n) in [(false, "circle", 1), (true, "rectangle", 4)] {
        let (doc, losses) = write(&offset_model(rect)).unwrap();
        if rect {
            only_joints_assumed(&losses);
        } else {
            assert!(losses.is_empty(), "{losses:?}");
        }
        let sketch = &doc["features"][0]["sketch"];
        let chain = &sketch["offsets"][0];
        assert_eq!(chain["closed"], true);
        assert_eq!(chain["distance"], -2.0);
        assert_eq!(chain["sources"].as_array().unwrap().len(), n);
        assert_eq!(chain["outputs"].as_array().unwrap().len(), n);
        let dim = &sketch["constraints"][0];
        assert_eq!(dim["type"], "offset_distance");
        assert_eq!(dim["output"], chain["outputs"][0]);
        assert_eq!(dim["param"], "d");
        assert_eq!(dim["value"], 2.0);
        assert_eq!(dim["reverse"], true);
        for (d, edits) in [(2.0, &[][..]), (5.0, &["d=5 mm"][..])] {
            eval_cli(name, &doc, edits, |report| {
                assert_eq!(report["body_count"], 1);
                let body = &report["bodies"][0];
                let (area, low, high) = if rect {
                    (
                        (40.0 + 2.0 * d) * (20.0 + 2.0 * d),
                        [-d, -d],
                        [40.0 + d, 20.0 + d],
                    )
                } else {
                    let r = 10.0 + d;
                    (PI * r * r, [-r, -r], [r, r])
                };
                volume(body, 3.0 * area);
                for (key, xy) in [("min", low), ("max", high)] {
                    for (i, expected) in xy.into_iter().enumerate() {
                        assert!(
                            (body["bbox"][key][i].as_f64().unwrap() - expected).abs()
                                < POSITION_ERROR_MM
                        );
                    }
                }
            });
        }
    }
}

#[test]
fn closed_line_and_arc_offset_keeps_tangent_joins_on_rebuild() {
    let mut ir = offset_model(true);
    let stadium = |r| {
        [
            design::line([100.0, 5.0 - r], [120.0, 5.0 - r]),
            design::arc([120.0, 5.0], r, -PI / 2.0, PI / 2.0),
            design::line([120.0, 5.0 + r], [100.0, 5.0 + r]),
            design::arc([100.0, 5.0], r, PI / 2.0, 1.5 * PI),
        ]
    };
    for (entity, curve) in ir
        .design
        .sketch_entities
        .iter_mut()
        .zip([5.0, 7.0].into_iter().flat_map(stadium))
    {
        entity.definition = EntityDefinition::Free(curve);
    }
    let (doc, losses) = write(&ir).unwrap();
    only_joints_assumed(&losses);
    let sketch = &doc["features"][0]["sketch"];
    assert_eq!(sketch["offsets"][0]["closed"], true);
    assert_eq!(sketch["curves"][5]["type"], "arc");
    for (r, edits) in [(7.0, &[][..]), (10.0, &["d=5 mm"][..])] {
        eval_cli("stadium", &doc, edits, |report| {
            assert_eq!(report["body_count"], 1);
            volume(&report["bodies"][0], 3.0 * (40.0 * r + PI * r * r));
        });
    }
}

#[test]
fn rounded_rectangle_offset_retires_arcs_and_reopens_with_sharp_corners() {
    let boundary = |r: f64| {
        [
            design::line([0.0, -r], [30.0, -r]),
            design::arc([30.0, 0.0], r, -PI / 2.0, 0.0),
            design::line([30.0 + r, 0.0], [30.0 + r, 10.0]),
            design::arc([30.0, 10.0], r, 0.0, PI / 2.0),
            design::line([30.0, 10.0 + r], [0.0, 10.0 + r]),
            design::arc([0.0, 10.0], r, PI / 2.0, PI),
            design::line([-r, 10.0], [-r, 0.0]),
            design::arc([0.0, 0.0], r, PI, 1.5 * PI),
        ]
    };
    let mut ir = model([5.0, 3.0].into_iter().flat_map(boundary).collect());
    for source in &mut ir.design.sketch_entities[..8] {
        source.construction = Some(true);
    }
    let distance = design::push_length(&mut ir, "Sketch", "d", 2.0);
    design::push_constraint(
        &mut ir,
        "Sketch",
        "inset",
        SketchRelation::Offset(SketchOffset {
            pairs: (0..8).map(|i| [id(i), id(i + 8)]).collect(),
            ..SketchOffset::new(distance)
        }),
    );
    let (doc, losses) = write(&ir).unwrap();
    only_joints_assumed(&losses);
    for (edits, area) in [
        (&[][..], 36.0 * 16.0 - (4.0 - PI) * 9.0),
        (&["d=6 mm"][..], 28.0 * 8.0),
    ] {
        eval_cli("rounded", &doc, edits, |report| {
            assert_eq!(report["body_count"], 1);
            volume(&report["bodies"][0], 3.0 * area);
        });
    }
    let curves = &doc["features"][0]["sketch"]["curves"];
    for i in 0..8 {
        assert_eq!(curves[8 + i]["b"], curves[8 + (i + 1) % 8]["a"]);
    }
}

#[test]
fn child_offset_listed_first_tracks_both_parent_edits() {
    let mut ir = model(
        [10.0, 12.0, 15.0]
            .map(|r| design::circle([0.0, 0.0], r))
            .to_vec(),
    );
    for source in &mut ir.design.sketch_entities[..2] {
        source.construction = Some(true);
    }
    let radius = design::push_length(&mut ir, "Sketch", "r", 10.0);
    design::push_constraint(
        &mut ir,
        "Sketch",
        "radius",
        SketchRelation::Radial {
            of: id(0),
            measure: RadialMeasure::Radius,
            value: radius,
        },
    );
    for (index, name, d) in [(1, "d2", 3.0), (0, "d1", 2.0)] {
        let Dimension::Parameter(param) = design::push_length::<Length>(&mut ir, "Sketch", name, d)
        else {
            panic!("unexpected branch")
        };
        design::push_constraint(
            &mut ir,
            "Sketch",
            name,
            SketchRelation::Offset(SketchOffset {
                pairs: vec![[id(index), id(index + 1)]],
                ..SketchOffset::new(Dimension::Negated(param))
            }),
        );
    }
    let (doc, losses) = write(&ir).unwrap();
    assert!(losses.is_empty());
    for (edits, r) in [
        (&[][..], 15.0),
        (&["r=20 mm"][..], 25.0),
        (&["d1=5 mm"][..], 18.0),
    ] {
        eval_cli("chained", &doc, edits, |report| {
            assert_eq!(report["body_count"], 1);
            volume(&report["bodies"][0], 3.0 * PI * r * r);
        });
    }
    let offsets = &doc["features"][0]["sketch"]["offsets"];
    assert_eq!(offsets[0]["outputs"], json!(["c2"]));
    assert_eq!(offsets[1]["outputs"], json!(["c3"]));
}

fn patterned(circular: bool) -> CadIr {
    let centers = if circular {
        [[10.0, 0.0], [0.0, 10.0], [-10.0, 0.0]]
    } else {
        [[10.0, 0.0], [22.0, 0.0], [34.0, 0.0]]
    };
    let mut ir = model(centers.map(|p| design::circle(p, 2.0)).to_vec());
    let radius = design::push_length(&mut ir, "Sketch", "seed_r", 2.0);
    design::push_constraint(
        &mut ir,
        "Sketch",
        "radius",
        SketchRelation::Radial {
            of: id(0),
            measure: RadialMeasure::Radius,
            value: radius,
        },
    );
    let count = Some(design::push_length(&mut ir, "Sketch", "n", 3.0));
    let parameter = ir.design.parameters.last_mut().unwrap();
    parameter.kind = Some(ValueKind::Integer);
    parameter.value = Some(ParameterValue::Integer(3));
    parameter.definition = ParameterDefinition::Expression(Expression::Neutral(Neutral(
        parse("3", &[], &[]).unwrap(),
    )));
    let layout = if circular {
        let span = Some(design::push_length(&mut ir, "Sketch", "alpha", PI));
        let parameter = ir.design.parameters.last_mut().unwrap();
        parameter.kind = Some(ValueKind::Quantity(Quantity::ANGLE));
        parameter.definition = ParameterDefinition::Expression(Expression::Neutral(Neutral(
            parse("180[deg]", &[], &[]).unwrap(),
        )));
        SketchPatternLayout::Circular {
            center: Operand::Frame(PrincipalEntity::Origin),
            spacing: Spacing::Span { count, span },
            sides: None,
        }
    } else {
        let pitch = Some(design::push_length(&mut ir, "Sketch", "pitch", 12.0));
        SketchPatternLayout::Linear {
            directions: vec![SketchPatternAxis {
                direction: Some(SketchPatternDirection::Angle(Dimension::Literal(
                    Angle::new(0.0).unwrap(),
                ))),
                ..SketchPatternAxis::new(Spacing::Pitch { count, pitch })
            }],
        }
    };
    design::push_constraint(
        &mut ir,
        "Sketch",
        "copies",
        SketchRelation::Pattern(Box::new(SketchPattern {
            seeds: vec![id(0)],
            instances: (1..=2)
                .map(|i| SketchPatternInstance {
                    entities: vec![id(usize::try_from(i).unwrap())],
                    ..SketchPatternInstance::new(InstanceIndex(vec![i]))
                })
                .collect(),
            ..SketchPattern::new(layout)
        })),
    );
    ir
}

#[test]
fn pattern_edits_move_and_resize_all_copies_and_survive_reopen() {
    for (circular, name) in [(false, "linear"), (true, "circular")] {
        let (doc, losses) = write(&patterned(circular)).unwrap();
        assert!(losses.is_empty(), "{losses:?}");
        let sketch = &doc["features"][0]["sketch"];
        let pattern = &sketch["patterns"][0];
        assert_eq!(pattern["entities"], json!(["c1"]));
        assert_eq!(pattern["kind"]["count"], 3);
        assert_eq!(pattern["instances"].as_array().unwrap().len(), 2);
        let key = if circular { "angle" } else { "spacing" };
        assert_eq!(
            pattern["expressions"][key],
            if circular { "alpha" } else { "pitch" }
        );
        assert!(
            pattern["expressions"]["count"] == "n"
                || (circular && pattern["count_expression"] == "n")
        );
        let constraints = sketch["constraints"].as_array().unwrap();
        assert_eq!(constraints[0]["param"], "seed_r");
        for instance in pattern["instances"].as_array().unwrap() {
            let ids = instance["constraints"].as_array().unwrap();
            assert_eq!(ids.len(), 2);
            for kind in ["pattern_point", "pattern_radius"] {
                assert!(constraints
                    .iter()
                    .any(|c| c["type"] == kind && ids.contains(&c["id"])));
            }
        }
        let edit = if circular {
            "alpha=120 deg"
        } else {
            "pitch=15 mm"
        };
        for (edits, count, r, step) in [
            (&[][..], 3, 2.0, if circular { 90.0 } else { 12.0 }),
            (
                &[edit, "n=4", "seed_r=3 mm"][..],
                4,
                3.0,
                if circular { 40.0 } else { 15.0 },
            ),
            (&["n=2"][..], 2, 2.0, if circular { 180.0 } else { 12.0 }),
        ] {
            eval_cli(name, &doc, edits, |report| {
                let bodies = report["bodies"].as_array().unwrap();
                assert_eq!(bodies.len(), usize::try_from(count).unwrap());
                for i in 0..count {
                    let t: f64 = step * f64::from(i);
                    let [x, y] = if circular {
                        [10.0 * t.to_radians().cos(), 10.0 * t.to_radians().sin()]
                    } else {
                        [10.0 + t, 0.0]
                    };
                    let body = bodies
                        .iter()
                        .find(|b| {
                            let c = &b["center_of_mass"];
                            (c[0].as_f64().unwrap() - x).hypot(c[1].as_f64().unwrap() - y)
                                < POSITION_ERROR_MM
                        })
                        .unwrap_or_else(|| panic!("missing copy at {x}, {y} in {report}"));
                    volume(body, 3.0 * PI * r * r);
                }
            });
        }
    }
}

#[test]
fn a_negative_pattern_extent_is_written_as_the_other_direction() {
    let mut ir = patterned(false);
    let pattern = ir
        .design
        .sketch_constraints
        .iter_mut()
        .find_map(|constraint| match &mut constraint.relation {
            SketchRelation::Pattern(pattern) => Some(pattern),
            _ => None,
        })
        .unwrap();
    let SketchPatternLayout::Linear { directions } = &mut pattern.layout else {
        panic!("linear")
    };
    let Spacing::Pitch { count, .. } = &directions[0].spacing else {
        panic!("pitch")
    };
    directions[0].direction = Some(SketchPatternDirection::Angle(Dimension::Literal(
        Angle::new(PI).unwrap(),
    )));
    directions[0].spacing = Spacing::Span {
        count: count.clone(),
        span: Some(Dimension::Literal(Length::new(-24.0).unwrap())),
    };
    let (doc, _) = write(&ir).unwrap();
    let kind = &doc["features"][0]["sketch"]["patterns"][0]["kind"];
    assert_eq!(kind["row"]["extent"], "24 mm");
    assert_eq!(kind["reversed"], true);
}

#[test]
fn a_point_pattern_links_the_seed_and_copy_point_ids() {
    let mut ir = patterned(false);
    ir.design.sketch_constraints.remove(0);
    for (entity, x) in ir.design.sketch_entities.iter_mut().zip([10.0, 22.0, 34.0]) {
        entity.definition = EntityDefinition::Free(PlanarCurve::Point(design::point(x, 0.0)));
    }
    ir.design.sketch_entities.push(design::entity(
        &design::sketch_id("Sketch"),
        "outline",
        design::circle([0.0, 0.0], 2.0),
    ));
    let (doc, _) = write(&ir).unwrap();
    let sketch = &doc["features"][0]["sketch"];
    let pattern = &sketch["patterns"][0];
    assert_eq!(pattern["entities"], json!(["p3"]));
    assert_eq!(pattern["instances"][0]["points"], json!([["p3", "p4"]]));
    assert_eq!(pattern["instances"][1]["points"], json!([["p3", "p5"]]));
    assert_eq!(sketch["constraints"].as_array().unwrap().len(), 2);
    eval_cli("points", &doc, &["n=4", "pitch=10 mm"], |report| {
        assert_eq!(report["body_count"], 1);
        volume(&report["bodies"][0], 12.0 * PI);
    });
}

#[test]
fn mismatched_offsets_and_ambiguous_patterns_are_refused() {
    let mut wrong = offset_model(false);
    wrong.design.sketch_entities[1].definition =
        EntityDefinition::Free(design::circle([0.0, 0.0], 8.0));
    assert!(matches!(write(&wrong), Err(EncodeError::Failed(_))));
    for circular in [false, true] {
        let mut wrong = patterned(circular);
        wrong.design.sketch_entities[2].definition =
            EntityDefinition::Free(design::circle([34.0, 0.0], 2.01));
        assert!(matches!(write(&wrong), Err(EncodeError::Failed(_))));

        let mut duplicate = patterned(circular);
        let SketchRelation::Pattern(pattern) = &mut duplicate.design.sketch_constraints[1].relation
        else {
            panic!("unexpected branch")
        };
        pattern.instances[1].index = InstanceIndex(vec![1]);
        assert!(matches!(write(&duplicate), Err(EncodeError::Failed(_))));

        let mut missing = patterned(circular);
        let SketchRelation::Pattern(pattern) = &mut missing.design.sketch_constraints[1].relation
        else {
            panic!("unexpected branch")
        };
        pattern.instances.pop();
        assert!(matches!(write(&missing), Err(EncodeError::Failed(_))));
    }
    let mut native = patterned(true);
    native.design.sketch_constraints[1].relation = SketchRelation::Native {
        kind: cadmpeg_core::nonblank_literal!("f3d:circular_pattern"),
        operands: vec![
            Operand::Frame(PrincipalEntity::Origin),
            Operand::Entity(id(0)),
            Operand::Entity(id(1)),
            Operand::Entity(id(2)),
        ],
        values: Vec::new(),
    };
    assert!(matches!(write(&native), Err(EncodeError::Failed(_))));
}

#[test]
fn pattern_copies_cannot_be_fixed_or_share_points_with_unrelated_curves() {
    let mut fixed = patterned(false);
    design::push_constraint(
        &mut fixed,
        "Sketch",
        "lock",
        SketchRelation::Fixed {
            of: Operand::Entity(id(1)),
        },
    );
    assert!(matches!(write(&fixed), Err(EncodeError::Failed(_))));
    let mut shared = patterned(false);
    shared.design.sketch_entities.push(design::entity(
        &design::sketch_id("Sketch"),
        "extra",
        design::circle([22.0, 0.0], 1.0),
    ));
    assert!(write(&shared).is_ok());
    design::push_defining_point(
        &mut shared,
        "Sketch",
        "center",
        [22.0, 0.0],
        &[
            ("Sketch-1", DefiningRole::Center),
            ("extra", DefiningRole::Center),
        ],
    );
    assert!(matches!(write(&shared), Err(EncodeError::Failed(_))));
}

fn copied_corner() -> CadIr {
    let corner = |x: f64| {
        [
            design::line([x, 0.0], [x + 4.0, 0.0]),
            design::line([x + 4.0, 0.0], [x + 4.0, 4.0]),
        ]
    };
    let mut ir = model([0.0, 12.0].into_iter().flat_map(corner).collect());
    for entity in &mut ir.design.sketch_entities {
        entity.construction = Some(true);
    }
    ir.design.sketch_entities.push(design::entity(
        &design::sketch_id("Sketch"),
        "outline",
        design::circle([0.0, 40.0], 2.0),
    ));
    design::push_constraint(
        &mut ir,
        "Sketch",
        "copies",
        SketchRelation::Pattern(Box::new(SketchPattern {
            seeds: vec![id(0), id(1)],
            instances: vec![SketchPatternInstance {
                entities: vec![id(2), id(3)],
                ..SketchPatternInstance::new(InstanceIndex(vec![1]))
            }],
            ..SketchPattern::new(SketchPatternLayout::Linear {
                directions: vec![SketchPatternAxis {
                    direction: Some(SketchPatternDirection::Angle(Dimension::Literal(
                        Angle::new(0.0).unwrap(),
                    ))),
                    ..SketchPatternAxis::new(Spacing::Pitch {
                        count: Some(Dimension::Literal(2)),
                        pitch: Some(Dimension::Literal(Length::new(12.0).unwrap())),
                    })
                }],
            })
        })),
    );
    ir
}

#[test]
fn a_joint_of_a_pattern_seed_or_of_its_copy_is_a_joint_of_both() {
    for (x, first, second) in [
        (4.0, "Sketch-0", "Sketch-1"),
        (16.0, "Sketch-2", "Sketch-3"),
    ] {
        let mut ir = copied_corner();
        design::push_defining_point(
            &mut ir,
            "Sketch",
            "joint",
            [x, 0.0],
            &[(first, DefiningRole::End), (second, DefiningRole::Start)],
        );
        let (doc, losses) = write(&ir).unwrap();
        assert!(losses.is_empty(), "{losses:?}");
        let sketch = &doc["features"][0]["sketch"];
        let curves = &sketch["curves"];
        assert_eq!(curves[0]["b"], curves[1]["a"]);
        assert_eq!(curves[2]["b"], curves[3]["a"]);
        let pairs = &sketch["patterns"][0]["instances"][0]["points"];
        assert_eq!(pairs.as_array().unwrap().len(), 3);
        eval_cli("corner", &doc, &[], |report| {
            assert_eq!(report["body_count"], 1);
        });
    }
}

fn only_joints_assumed(losses: &[LossNote]) {
    let [loss] = losses else {
        panic!("{losses:?}");
    };
    assert_eq!(loss.code.local_code(), "writer.sketch-joint-assumed");
}

#[test]
fn a_dimension_drives_a_profile_whose_corners_the_source_does_not_join() {
    let mut ir = model(design::polygon(&[
        [0.0, 0.0],
        [20.0, 0.0],
        [20.0, 10.0],
        [0.0, 10.0],
    ]));
    let width = design::push_length(&mut ir, "Sketch", "w", 20.0);
    design::push_constraint(
        &mut ir,
        "Sketch",
        "width",
        SketchRelation::Length {
            of: vec![id(0)],
            value: width,
        },
    );
    for (name, line) in [("bottom", 0), ("top", 2)] {
        let a = Operand::Entity(id(line));
        let relation = SketchRelation::Horizontal { a, b: None };
        design::push_constraint(&mut ir, "Sketch", name, relation);
    }
    for (name, line) in [("right", 1), ("left", 3)] {
        let a = Operand::Entity(id(line));
        let relation = SketchRelation::Vertical { a, b: None };
        design::push_constraint(&mut ir, "Sketch", name, relation);
    }
    let height = SketchRelation::Length {
        of: vec![id(1)],
        value: Dimension::Literal(Length::new(10.0).unwrap()),
    };
    design::push_constraint(&mut ir, "Sketch", "height", height);
    let (doc, losses) = write(&ir).unwrap();
    only_joints_assumed(&losses);
    for (edits, width) in [(&[][..], 20.0), (&["w=30 mm"][..], 30.0)] {
        eval_cli("untied", &doc, edits, |report| {
            assert_eq!(report["body_count"], 1);
            volume(&report["bodies"][0], 3.0 * width * 10.0);
        });
    }
}

#[test]
fn an_offset_follows_an_edit_of_a_source_whose_corners_are_not_joined() {
    let mut ir = offset_model(true);
    let width = design::push_length(&mut ir, "Sketch", "w", 40.0);
    let height = Dimension::Literal(Length::new(20.0).unwrap());
    for (name, line, value) in [("width", 0, width), ("height", 1, height)] {
        let of = vec![id(line)];
        design::push_constraint(
            &mut ir,
            "Sketch",
            name,
            SketchRelation::Length { of, value },
        );
    }
    for line in 0..4 {
        let a = Operand::Entity(id(line));
        let relation = if line % 2 == 0 {
            SketchRelation::Horizontal { a, b: None }
        } else {
            SketchRelation::Vertical { a, b: None }
        };
        design::push_constraint(&mut ir, "Sketch", &format!("side-{line}"), relation);
    }
    let (doc, losses) = write(&ir).unwrap();
    only_joints_assumed(&losses);
    for (edits, width) in [(&[][..], 40.0), (&["w=50 mm"][..], 50.0)] {
        eval_cli("untied-offset", &doc, edits, |report| {
            assert_eq!(report["body_count"], 1);
            volume(&report["bodies"][0], 3.0 * (width + 4.0) * 24.0);
        });
    }
}

fn annotated() -> CadIr {
    let mut ir = model(vec![design::circle([0.0, 0.0], 10.0)]);
    let mut text = design::entity(
        &design::sketch_id("Sketch"),
        "label",
        PlanarCurve::Point(design::point(3.0, 4.0)),
    );
    text.definition = EntityDefinition::Defined {
        form: Box::new(EntityForm::Text(Box::new(SketchText::new(
            cadmpeg_core::serde_erase::json::from_value(json!({"content": "Label"})).unwrap(),
        )))),
        solved: None,
    };
    text.construction = Some(true);
    ir.design.sketch_entities.push(text);
    let mut anchor = design::entity(
        &design::sketch_id("Sketch"),
        "anchor",
        PlanarCurve::Point(design::point(3.0, 4.0)),
    );
    anchor.construction = Some(true);
    anchor.roles.push(EntityRole {
        of: design::entity_id("label"),
        role: DefiningRole::Anchor,
    });
    ir.design.sketch_entities.push(anchor);
    ir
}

#[test]
fn unused_sketch_text_has_one_warning_and_no_curve() {
    let (doc, losses) = write(&annotated()).unwrap();
    assert_eq!(losses.len(), 1);
    assert_eq!(losses[0].code.local_code(), "writer.sketch-text-omitted");
    assert_eq!(losses[0].severity, Severity::Warning);
    assert!(losses[0]
        .message
        .contains(design::entity_id("label").as_str()));
    assert!(losses[0]
        .message
        .contains(design::entity_id("anchor").as_str()));
    let sketch = &doc["features"][0]["sketch"];
    assert_eq!(sketch["curves"].as_array().unwrap().len(), 1);
    assert_eq!(sketch["points"].as_array().unwrap().len(), 2);
    eval_cli("text", &doc, &[], |report| {
        assert_eq!(report["body_count"], 1);
        volume(&report["bodies"][0], 300.0 * PI);
    });
}

#[test]
fn a_profile_that_selects_only_the_circle_leaves_ordinary_text_unused() {
    let mut ir = annotated();
    ir.design.sketch_entities[1].construction = None;
    design::extrude(&mut ir, "Solid").profile = design::picked(PickTarget::SketchEntity(id(0)));
    let (doc, losses) = write(&ir).unwrap();
    assert_eq!(losses.len(), 1);
    assert_eq!(losses[0].code.local_code(), "writer.sketch-text-omitted");
    eval_cli("picked-circle", &doc, &[], |report| {
        volume(&report["bodies"][0], 300.0 * PI);
    });
}

#[test]
fn a_whole_ellipse_sketch_can_omit_only_construction_text() {
    use cadmpeg_ir::design::selection::{BoundaryUse, SketchRegion};
    let mut ir = annotated();
    ir.design.sketch_entities[0].definition = EntityDefinition::Free(PlanarCurve::Ellipse {
        center: design::point(0.0, 0.0),
        major: cadmpeg_ir::scalar::UnitVector2::new([1.0, 0.0]).unwrap(),
        radii: [10.0, 5.0].map(|r| cadmpeg_ir::scalar::PositiveLength::new(r).unwrap()),
        range: None,
    });
    let sketch = design::sketch_id("Sketch");
    design::extrude(&mut ir, "Solid").profile = design::picked(PickTarget::Sketch(sketch.clone()));
    let (doc, losses) = write(&ir).unwrap();
    assert_eq!(losses.len(), 1);
    assert_eq!(doc["features"][1]["profiles"]["type"], "all");
    eval_cli("construction-text-ellipse", &doc, &[], |report| {
        volume(&report["bodies"][0], 150.0 * PI);
    });
    ir.design.sketch_entities[1].construction = Some(false);
    assert!(matches!(write(&ir), Err(EncodeError::Failed(_))));
    for target in [
        PickTarget::SketchEntity(id(0)),
        PickTarget::SketchRegion {
            sketch,
            region: SketchRegion {
                outer: vec![BoundaryUse::whole(id(0))],
                ..SketchRegion::new()
            },
        },
    ] {
        design::extrude(&mut ir, "Solid").profile = design::picked(target);
        let (doc, losses) = write(&ir).unwrap();
        assert_eq!(losses.len(), 1);
        assert_eq!(doc["features"][1]["profiles"]["loops"], json!([["c1"]]));
        eval_cli("picked-ellipse", &doc, &[], |report| {
            volume(&report["bodies"][0], 150.0 * PI);
        });
    }
}

#[test]
fn even_inactive_constraints_roles_and_later_profile_picks_protect_text() {
    let label = design::entity_id("label");
    let mut ir = annotated();
    design::push_constraint(
        &mut ir,
        "Sketch",
        "lock",
        SketchRelation::Fixed {
            of: Operand::Entity(label.clone()),
        },
    );
    ir.design.sketch_constraints[0].active = Some(Dimension::Literal(false));
    assert!(matches!(write(&ir), Err(EncodeError::Failed(_))));
    ir.design.sketch_constraints[0].relation = SketchRelation::Fixed {
        of: Operand::Entity(design::entity_id("anchor")),
    };
    assert!(matches!(write(&ir), Err(EncodeError::Failed(_))));

    let mut ir = annotated();
    let mut point = design::entity(
        &design::sketch_id("Sketch"),
        "p",
        PlanarCurve::Point(design::point(0.0, 0.0)),
    );
    point.roles.push(EntityRole {
        of: label.clone(),
        role: DefiningRole::Center,
    });
    ir.design.sketch_entities.push(point);
    assert!(matches!(write(&ir), Err(EncodeError::Failed(_))));

    let mut ir = annotated();
    design::extrude(&mut ir, "Solid").profile = design::picked(PickTarget::SketchEntity(label));
    assert!(matches!(write(&ir), Err(EncodeError::Failed(_))));

    let mut ir = annotated();
    ir.design.sketch_entities.pop();
    ir.design.sketch_entities[1].definition = EntityDefinition::Defined {
        form: Box::new(EntityForm::Native(cadmpeg_core::nonblank_literal!(
            "f3d:text"
        ))),
        solved: None,
    };
    assert!(matches!(write(&ir), Err(EncodeError::Failed(_))));
    ir.design.sketch_entities[1].definition = EntityDefinition::Defined {
        form: Box::new(EntityForm::Native(cadmpeg_core::nonblank_literal!(
            "f3d:projection"
        ))),
        solved: None,
    };
    assert!(matches!(write(&ir), Err(EncodeError::Failed(_))));
    let mut ir = annotated();
    let EntityDefinition::Defined { solved, .. } = &mut ir.design.sketch_entities[1].definition
    else {
        panic!("unexpected branch")
    };
    *solved = Some(design::circle([0.0, 0.0], 2.0));
    assert!(matches!(write(&ir), Err(EncodeError::Failed(_))));
}

#[test]
fn a_native_kind_is_not_a_neutral_coincidence() {
    let mut ir = model(vec![design::circle([0.0, 0.0], 10.0)]);
    let mut operands = Vec::new();
    for key in ["first", "second", "third"] {
        ir.design.sketch_entities.push(design::entity(
            &design::sketch_id("Sketch"),
            key,
            PlanarCurve::Point(design::point(3.0, 4.0)),
        ));
        operands.push(Operand::Entity(design::entity_id(key)));
    }
    design::push_constraint(
        &mut ir,
        "Sketch",
        "group",
        SketchRelation::Native {
            kind: cadmpeg_core::nonblank_literal!("f3d:coincident"),
            operands,
            values: Vec::new(),
        },
    );
    assert!(matches!(write(&ir), Err(EncodeError::Failed(_))));
}

#[test]
fn both_grid_axes_keep_their_indices_when_the_first_count_shrinks() {
    let mut ir = patterned(false);
    let pitch = design::push_length(&mut ir, "Sketch", "dy", 20.0);
    let SketchRelation::Pattern(grid) = &mut ir.design.sketch_constraints[1].relation else {
        panic!("unexpected branch")
    };
    let SketchPatternLayout::Linear { directions } = &mut grid.layout else {
        panic!("unexpected branch")
    };
    directions.push(SketchPatternAxis {
        direction: Some(SketchPatternDirection::Angle(Dimension::Literal(
            Angle::new(PI / 2.0).unwrap(),
        ))),
        ..SketchPatternAxis::new(Spacing::Pitch {
            count: Some(Dimension::Literal(2)),
            pitch: Some(pitch),
        })
    });
    for instance in &mut grid.instances {
        instance.index.0.push(0);
    }
    for i in 0..3 {
        let key = format!("Sketch-{}", i + 3);
        ir.design.sketch_entities.push(design::entity(
            &design::sketch_id("Sketch"),
            &key,
            design::circle([10.0 + 12.0 * f64::from(i), 20.0], 2.0),
        ));
        grid.instances.push(SketchPatternInstance {
            entities: vec![design::entity_id(&key)],
            ..SketchPatternInstance::new(InstanceIndex(vec![i, 1]))
        });
    }
    let (doc, losses) = write(&ir).unwrap();
    assert!(losses.is_empty());
    let pattern = &doc["features"][0]["sketch"]["patterns"][0];
    assert_eq!(pattern["expressions"]["spacing2"], "dy");
    assert_eq!(pattern["kind"]["count2"], 2);
    assert_eq!(pattern["instances"].as_array().unwrap().len(), 5);
    eval_cli("grid", &doc, &["n=2", "dy=13 mm"], |report| {
        let bodies = report["bodies"].as_array().unwrap();
        assert_eq!(bodies.len(), 4);
        for x in [10.0, 22.0] {
            for y in [0.0, 13.0] {
                assert!(bodies.iter().any(|body| {
                    let c = &body["center_of_mass"];
                    (c[0].as_f64().unwrap() - x).hypot(c[1].as_f64().unwrap() - y)
                        < POSITION_ERROR_MM
                }));
            }
        }
    });
}
