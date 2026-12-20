// SPDX-License-Identifier: Apache-2.0
//! Split face, attached sketch, cut, identical pattern, and a second body.
//!
//! Route A is a neutral model. Route C is the same model in the shape a Fusion
//! decode produces. Both write one `SolidCraft` document. Live volumes are
//! checked by `scripts/verify-solidcraft-cli.py`.

use std::collections::BTreeMap;
use std::io::Cursor;

use cadmpeg_core::json;
use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeInput, Encoder};
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::design::construction::{
    kinds, Construction, ConstructionInput, FrameValue, InputReference, InputRole, PlaneValue,
    Relation, ScalarDimension, Subject,
};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::expr::{Expression, ExpressionDialect, ExpressionToken, Neutral, Node};
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::names::{
    GenerationRole, NameKind, NativeName, NativeNameValue, SplitSide, TopoName,
};
use cadmpeg_ir::design::ops::body::{
    AdjustAgainst, Kept, Pattern, PatternInstances, PatternMethod, PatternSeeds, PieceForm, Split,
    SplitMethod, SplitMode, SplitTool,
};
use cadmpeg_ir::design::ops::datum::{Datum, DatumElement};
use cadmpeg_ir::design::ops::shared::{
    Limit, LinearLayout, LinearRun, PatternLayout, PatternRun, RunSides, Spacing, Span,
};
use cadmpeg_ir::design::ops::sketch::{
    DefiningRole, DistanceAxis, EntityRole, Operand, Planar, PlanarCurve, SketchPlane,
    SketchRelation,
};
use cadmpeg_ir::design::ops::swept::ExtrudeDirection;
use cadmpeg_ir::design::options::{Boolean, BooleanOp, NativeOption, Targets};
use cadmpeg_ir::design::parameter::{ParameterDefinition, ParameterValue};
use cadmpeg_ir::design::selection::{
    Anchor, Members, PickTarget, Picks, PrincipalEntity, Selection, Witness,
};
use cadmpeg_ir::design::units::{Unit, ValueKind};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::report::Severity;
use cadmpeg_ir::scalar::{Length, NonNegativeReal};
use cadmpeg_ir::units::{FinitePoint3, UnitVector3};
use cadmpeg_test_support::design;
use serde_json::Value;

const FEATURES: [&str; 9] = [
    "Sketch1",
    "Extrude1",
    "SplitPlane",
    "SplitFace1",
    "Sketch2",
    "Cut1",
    "Pattern1",
    "Sketch3",
    "Extrude2",
];

fn point3(at: [f64; 3]) -> FinitePoint3 {
    FinitePoint3::new(Point3::new(at[0], at[1], at[2])).unwrap()
}

fn frame_at(origin: [f64; 3]) -> FrameValue {
    FrameValue {
        origin: point3(origin),
        x_axis: UnitVector3::X_AXIS,
        y_axis: UnitVector3::Y_AXIS,
        z_axis: UnitVector3::Z_AXIS,
    }
}

fn plane_value(origin: [f64; 3]) -> PlaneValue {
    PlaneValue {
        origin: point3(origin),
        normal: UnitVector3::X_AXIS,
        x_axis: UnitVector3::Y_AXIS,
    }
}

fn witness(at: [f64; 3]) -> Witness {
    Witness {
        point: Some(point3(at)),
        ..Witness::default()
    }
}

fn length(ir: &mut CadIr, owner: &str, key: &str, millimetres: f64) -> Dimension<Length> {
    design::push_length(ir, owner, key, millimetres)
}

fn count(ir: &mut CadIr, owner: &str, key: &str, value: u32) -> Dimension<u32> {
    let number = f64::from(value);
    let dimension = design::push_length(ir, owner, key, number);
    let Dimension::Parameter(id) = &dimension else {
        panic!("count parameter");
    };
    let parameter = ir
        .design
        .parameters
        .iter_mut()
        .find(|parameter| &parameter.id == id)
        .unwrap();
    parameter.kind = Some(ValueKind::Integer);
    parameter.unit = None;
    parameter.value = Some(ParameterValue::Integer(i64::from(value)));
    parameter.definition =
        ParameterDefinition::Expression(Expression::Neutral(Neutral(Node::Number {
            value: NonNegativeReal::new(number).unwrap(),
            unit: Unit(Vec::new()),
        })));
    dimension
}

fn relation(ir: &mut CadIr, sketch: &str, key: &str, relation: SketchRelation<Planar>) {
    design::push_constraint(ir, sketch, key, relation);
}

fn point_of(sketch: &str, index: usize) -> Operand<Planar> {
    Operand::Entity(design::entity_id(&format!("{sketch}-p{index}")))
}

fn line_of(sketch: &str, index: usize) -> Operand<Planar> {
    Operand::Entity(design::entity_id(&format!("{sketch}-{index}")))
}

fn origin() -> Operand<Planar> {
    Operand::Frame(PrincipalEntity::Origin)
}

fn distance(
    a: Operand<Planar>,
    b: Operand<Planar>,
    along: DistanceAxis<Planar>,
    value: Dimension<Length>,
) -> SketchRelation<Planar> {
    SketchRelation::Distance {
        a,
        b,
        along: Some(along),
        doubled: None,
        value,
    }
}

fn push_corners(ir: &mut CadIr, sketch: &str, corners: [[f64; 2]; 4]) {
    for (index, corner) in corners.into_iter().enumerate() {
        let mut entity = design::entity(
            &design::sketch_id(sketch),
            &format!("{sketch}-p{index}"),
            PlanarCurve::Point(design::point(corner[0], corner[1])),
        );
        let end = (index + 3) % 4;
        entity.roles = vec![
            EntityRole {
                of: design::entity_id(&format!("{sketch}-{index}")),
                role: DefiningRole::Start,
            },
            EntityRole {
                of: design::entity_id(&format!("{sketch}-{end}")),
                role: DefiningRole::End,
            },
        ];
        ir.design.sketch_entities.push(entity);
    }
}

fn align(ir: &mut CadIr, sketch: &str) {
    for index in 0..4 {
        let horizontal = index % 2 == 0;
        let edge = line_of(sketch, index);
        relation(
            ir,
            sketch,
            &format!("{sketch}-axis-{index}"),
            if horizontal {
                SketchRelation::Horizontal { a: edge, b: None }
            } else {
                SketchRelation::Vertical { a: edge, b: None }
            },
        );
    }
}

fn constructed(
    inputs: Vec<ConstructionInput>,
    resolved: Option<PlaneValue>,
) -> Construction<kinds::Plane> {
    Construction {
        inputs,
        after: Vec::new(),
        solution: None,
        mode: None,
        resolved,
        resolved_in: BTreeMap::new(),
    }
}

fn picks(target: PickTarget) -> ConstructionInput {
    ConstructionInput {
        role: Some(InputRole {
            subject: Subject::Whole,
            relation: Relation::Coincident,
        }),
        reference: Some(InputReference::Picks(design::picked(target))),
        value: None,
        reversed: None,
    }
}

fn offset_of(distance: Dimension<Length>) -> ConstructionInput {
    ConstructionInput {
        role: Some(InputRole {
            subject: Subject::Whole,
            relation: Relation::Offset,
        }),
        reference: Some(InputReference::Picks(design::picked(
            PickTarget::Principal {
                entity: PrincipalEntity::YzPlane,
                container: None,
            },
        ))),
        value: Some(ScalarDimension::Length(distance)),
        reversed: None,
    }
}

fn with_witness(mut input: ConstructionInput, at: Witness) -> ConstructionInput {
    let Some(InputReference::Picks(selection)) = &mut input.reference else {
        panic!("pick");
    };
    let Picks::Named(picks) = &mut selection.picks else {
        panic!("named pick");
    };
    let mut items = picks.clone().into_vec();
    items[0].witness = Some(at);
    selection.picks = Picks::Named(Members::new(items).unwrap());
    input
}

fn split_name(side: Option<SplitSide>, piece: Option<u32>) -> TopoName {
    TopoName::Split {
        feature: Some(design::feature_id("SplitFace1")),
        from: Box::new(TopoName::Generated {
            kind: NameKind::Face,
            feature: design::feature_id("Extrude1"),
            role: Some(GenerationRole::End),
            generator: None,
            index: None,
        }),
        piece,
        side,
    }
}

fn end_face() -> PickTarget {
    PickTarget::Entity(TopoName::Generated {
        kind: NameKind::Face,
        feature: design::feature_id("Extrude1"),
        role: Some(GenerationRole::End),
        generator: None,
        index: None,
    })
}

fn bind_amount(ir: &mut CadIr, feature: &str, amount: Dimension<Length>) {
    let extrude = design::extrude(ir, feature);
    let Some(Span::Between { end, .. }) = &mut extrude.span else {
        panic!("span");
    };
    **end = Limit::Amount(amount);
}

fn along_x(count: Dimension<u32>, pitch: Dimension<Length>) -> FeatureOperation {
    FeatureOperation::Pattern(Box::new(Pattern {
        seeds: PatternSeeds::Features {
            features: design::picked(PickTarget::FeatureResult(design::feature_id("Cut1"))),
            method: Some(PatternMethod::Identical),
        },
        layout: PatternLayout::Linear(LinearLayout {
            first: LinearRun {
                direction: Construction {
                    inputs: Vec::new(),
                    after: Vec::new(),
                    solution: None,
                    mode: None,
                    resolved: Some(UnitVector3::X_AXIS),
                    resolved_in: BTreeMap::new(),
                },
                run: PatternRun {
                    spacing: Spacing::Pitch {
                        count: Some(count),
                        pitch: Some(pitch),
                    },
                    sides: None,
                    seed: None,
                    increments: Vec::new(),
                },
            },
            second: None,
            seed_only: None,
        }),
        instances: PatternInstances::Implicit(Vec::new()),
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    }))
}

fn acceptance(fusion: bool) -> CadIr {
    let mut ir = design::cube();
    design::push_sketch(
        &mut ir,
        "Sketch1",
        design::frame(UnitVector3::Z_AXIS),
        design::polygon(&[[0.0, 0.0], [100.0, 0.0], [100.0, 40.0], [0.0, 40.0]]),
    );
    push_corners(
        &mut ir,
        "Sketch1",
        [[0.0, 0.0], [100.0, 0.0], [100.0, 40.0], [0.0, 40.0]],
    );
    let plate_w = length(&mut ir, "Sketch1", "plate_w", 100.0);
    let plate_d = length(&mut ir, "Sketch1", "plate_d", 40.0);
    relation(
        &mut ir,
        "Sketch1",
        "origin",
        SketchRelation::Coincident {
            a: origin(),
            b: point_of("Sketch1", 0),
        },
    );
    align(&mut ir, "Sketch1");
    relation(
        &mut ir,
        "Sketch1",
        "width",
        distance(
            point_of("Sketch1", 0),
            point_of("Sketch1", 1),
            DistanceAxis::Horizontal,
            plate_w,
        ),
    );
    relation(
        &mut ir,
        "Sketch1",
        "depth",
        distance(
            point_of("Sketch1", 1),
            point_of("Sketch1", 2),
            DistanceAxis::Vertical,
            plate_d,
        ),
    );
    design::push_extrusion(&mut ir, "Extrude1", "Sketch1", Boolean::NewBody, 20.0);
    let plate_h = length(&mut ir, "Extrude1", "plate_h", 20.0);
    bind_amount(&mut ir, "Extrude1", plate_h);

    let split_x = length(&mut ir, "SplitPlane", "split_x", 30.0);
    let frame = plane_value([30.0, 0.0, 0.0]);
    design::push_feature(
        &mut ir,
        "SplitPlane",
        FeatureOperation::Datum(Box::new(Datum {
            element: DatumElement::Plane(constructed(
                vec![offset_of(split_x)],
                Some(frame.clone()),
            )),
            link: None,
            native_options: BTreeMap::new(),
            source_settings: BTreeMap::new(),
        })),
    );
    design::push_feature(
        &mut ir,
        "SplitFace1",
        FeatureOperation::Split(Box::new(Split {
            mode: SplitMode::ByTools {
                targets: Some(witnessed(end_face(), witness([50.0, 20.0, 20.0]))),
                tools: SplitTool::Plane(Box::new(constructed(
                    vec![picks(PickTarget::Datum {
                        feature: design::feature_id("SplitPlane"),
                        part: None,
                    })],
                    Some(frame),
                ))),
                method: Some(SplitMethod::Intersect),
                kept: Some(Kept::All { form: None }),
            },
            native_options: BTreeMap::new(),
            source_settings: BTreeMap::new(),
        })),
    );

    design::push_sketch(
        &mut ir,
        "Sketch2",
        frame_at([0.0, 0.0, 20.0]),
        design::polygon(&[[40.0, 16.0], [48.0, 16.0], [48.0, 24.0], [40.0, 24.0]]),
    );
    let sketch = ir
        .design
        .sketches
        .iter_mut()
        .find(|sketch| sketch.id == design::sketch_id("Sketch2"))
        .unwrap();
    let SketchPlane::Placed(plane) = &mut sketch.plane else {
        panic!("sketch plane");
    };
    plane.inputs = vec![with_witness(
        picks(PickTarget::Entity(split_name(
            Some(SplitSide::Positive),
            None,
        ))),
        witness([50.0, 20.0, 20.0]),
    )];
    push_corners(
        &mut ir,
        "Sketch2",
        [[40.0, 16.0], [48.0, 16.0], [48.0, 24.0], [40.0, 24.0]],
    );
    let cut_x = length(&mut ir, "Sketch2", "cut_x", 40.0);
    let cut_y = length(&mut ir, "Sketch2", "cut_y", 16.0);
    let cut_w = length(&mut ir, "Sketch2", "cut_w", 8.0);
    let cut_d = length(&mut ir, "Sketch2", "cut_d", 8.0);
    align(&mut ir, "Sketch2");
    relation(
        &mut ir,
        "Sketch2",
        "cut-x",
        distance(
            origin(),
            point_of("Sketch2", 0),
            DistanceAxis::Horizontal,
            cut_x,
        ),
    );
    relation(
        &mut ir,
        "Sketch2",
        "cut-y",
        distance(
            origin(),
            point_of("Sketch2", 0),
            DistanceAxis::Vertical,
            cut_y,
        ),
    );
    relation(
        &mut ir,
        "Sketch2",
        "cut-w",
        distance(
            point_of("Sketch2", 0),
            point_of("Sketch2", 1),
            DistanceAxis::Horizontal,
            cut_w,
        ),
    );
    relation(
        &mut ir,
        "Sketch2",
        "cut-d",
        distance(
            point_of("Sketch2", 1),
            point_of("Sketch2", 2),
            DistanceAxis::Vertical,
            cut_d,
        ),
    );

    let mut cut = design::extrusion(
        design::sketch_id("Sketch2"),
        Boolean::Apply {
            op: BooleanOp::Cut,
            targets: Some(Targets::Selected(design::picked(
                PickTarget::FeatureResult(design::feature_id("Extrude1")),
            ))),
        },
        5.0,
    );
    cut.direction = Some(ExtrudeDirection::ProfileNormal {
        reversed: Some(Dimension::Literal(true)),
    });
    design::push_feature(&mut ir, "Cut1", FeatureOperation::Extrude(Box::new(cut)));
    let cut_depth = length(&mut ir, "Cut1", "cut_depth", 5.0);
    bind_amount(&mut ir, "Cut1", cut_depth);

    let pat_count = count(&mut ir, "Pattern1", "pat_count", 3);
    let pat_spacing = length(&mut ir, "Pattern1", "pat_spacing", 15.0);
    design::push_feature(&mut ir, "Pattern1", along_x(pat_count, pat_spacing));

    design::push_sketch(
        &mut ir,
        "Sketch3",
        design::frame(UnitVector3::Z_AXIS),
        design::polygon(&[[200.0, 0.0], [220.0, 0.0], [220.0, 20.0], [200.0, 20.0]]),
    );
    design::push_extrusion(&mut ir, "Extrude2", "Sketch3", Boolean::NewBody, 20.0);
    let b2_h = length(&mut ir, "Extrude2", "b2_h", 20.0);
    bind_amount(&mut ir, "Extrude2", b2_h);
    if fusion {
        shape_like_f3d(&mut ir);
    }
    ir.source = None;
    ir
}

fn native_name(record: i64) -> NativeName {
    NativeName {
        codec: cadmpeg_ir::codec_id!("f3d"),
        value: NativeNameValue::Integers(vec![record]),
    }
}

fn witnessed(target: PickTarget, at: Witness) -> cadmpeg_ir::design::selection::SetSelection {
    let mut picked: cadmpeg_ir::design::selection::SetSelection = design::picked(target);
    let Picks::Named(picks) = &mut picked.picks else {
        panic!("named");
    };
    let mut items = picks.clone().into_vec();
    items[0].witness = Some(at);
    picked.picks = Picks::Named(Members::new(items).unwrap());
    picked
}

fn stamp<O: cadmpeg_ir::design::selection::MemberOrder + Clone>(
    selection: &mut Selection<O>,
    record: i64,
) {
    let Picks::Named(picks) = &mut selection.picks else {
        panic!("named selection");
    };
    let mut items = picks.clone().into_vec();
    items[0].native = Some(native_name(record));
    selection.picks = Picks::Named(Members::new(items).unwrap());
}

fn unread_offset(distance: Dimension<Length>) -> ConstructionInput {
    ConstructionInput {
        role: Some(InputRole {
            subject: Subject::Whole,
            relation: Relation::Offset,
        }),
        reference: Some(InputReference::Picks(Selection {
            at: Anchor::Input,
            picks: Picks::Unread,
            native: None,
        })),
        value: Some(ScalarDimension::Length(distance)),
        reversed: None,
    }
}

fn inactive_axis() -> LinearRun {
    LinearRun {
        direction: Construction {
            inputs: vec![ConstructionInput {
                role: None,
                reference: Some(InputReference::Picks(Selection {
                    at: Anchor::Input,
                    picks: Picks::Unread,
                    native: None,
                })),
                value: None,
                reversed: None,
            }],
            after: Vec::new(),
            solution: None,
            mode: None,
            resolved: None,
            resolved_in: BTreeMap::new(),
        },
        run: PatternRun {
            spacing: Spacing::Pitch {
                count: Some(Dimension::Literal(1)),
                pitch: Some(Dimension::Literal(Length::ZERO)),
            },
            sides: Some(RunSides::One),
            seed: None,
            increments: Vec::new(),
        },
    }
}

fn shape_like_f3d(ir: &mut CadIr) {
    let FeatureOperation::Datum(datum) =
        &mut design::feature(ir, "SplitPlane").definition.operation
    else {
        panic!("datum");
    };
    let DatumElement::Plane(plane) = &mut datum.element else {
        panic!("plane");
    };
    let Some(ScalarDimension::Length(distance)) = plane.inputs[0].value.clone() else {
        panic!("offset");
    };
    plane.inputs = vec![unread_offset(distance)];

    let FeatureOperation::Split(split) =
        &mut design::feature(ir, "SplitFace1").definition.operation
    else {
        panic!("split");
    };
    split.source_settings.insert(
        cadmpeg_ir::codec_name!("f3d:extend_splitting_tool"),
        NativeOption::Bool(Dimension::Literal(true)),
    );
    let SplitMode::ByTools {
        targets,
        tools,
        kept,
        ..
    } = &mut split.mode
    else {
        panic!("tools");
    };
    *kept = Some(Kept::All {
        form: Some(PieceForm::Faces),
    });
    let Some(targets) = targets else {
        panic!("targets")
    };
    stamp(targets, 4);
    let SplitTool::Plane(tool) = tools else {
        panic!("tool")
    };
    tool.resolved = None;
    let Some(InputReference::Picks(selection)) = &mut tool.inputs[0].reference else {
        panic!("tool pick");
    };
    stamp(selection, 3);

    let sketch = ir
        .design
        .sketches
        .iter_mut()
        .find(|sketch| sketch.id == design::sketch_id("Sketch2"))
        .unwrap();
    let SketchPlane::Placed(plane) = &mut sketch.plane else {
        panic!("sketch");
    };
    let Some(InputReference::Picks(selection)) = &mut plane.inputs[0].reference else {
        panic!("sketch pick");
    };
    let Picks::Named(picks) = &mut selection.picks else {
        panic!("sketch picks");
    };
    let mut items = picks.clone().into_vec();
    let (feature, from) = match &items[0].target {
        PickTarget::Entity(TopoName::Split { feature, from, .. }) => {
            (feature.clone(), from.clone())
        }
        other => panic!("split piece: {other:?}"),
    };
    items[0].target = PickTarget::Entity(TopoName::Split {
        feature,
        from,
        piece: Some(1),
        side: None,
    });
    items[0].native = Some(native_name(5));
    selection.picks = Picks::Named(Members::new(items).unwrap());

    let FeatureOperation::Pattern(pattern) =
        &mut design::feature(ir, "Pattern1").definition.operation
    else {
        panic!("pattern");
    };
    let PatternSeeds::Features { features, .. } = &mut pattern.seeds else {
        panic!("seeds");
    };
    stamp(features, 7);
    let PatternLayout::Linear(layout) = &mut pattern.layout else {
        panic!("layout");
    };
    layout.seed_only = Some(Dimension::Literal(false));
    layout.second = Some(inactive_axis());
    layout.first.run.sides = Some(RunSides::One);

    for parameter in &mut ir.design.parameters {
        let Some(text) = fusion_text(parameter.value.as_ref()) else {
            continue;
        };
        parameter.definition = ParameterDefinition::Expression(Expression::Source {
            dialect: ExpressionDialect::Fusion,
            tokens: vec![ExpressionToken::Text(text)],
            unplaced: Vec::new(),
        });
    }
}

fn fusion_text(value: Option<&ParameterValue>) -> Option<String> {
    match value {
        Some(ParameterValue::Integer(value)) => Some(value.to_string()),
        Some(ParameterValue::Number(value)) => Some(format!("{} mm", value.get())),
        _ => None,
    }
}

fn encode(ir: &CadIr) -> (Value, Vec<LossNote>) {
    let mut bytes = Vec::new();
    let report = cadmpeg_codec_solidcraft::SolidcraftCodec
        .plan(
            EncodeInput::new(ir, None).with_target(TargetRequest::Explicit("solidcraft:json-v87")),
        )
        .unwrap()
        .write_to(&mut bytes)
        .unwrap();
    let document = cadmpeg_core::serde_erase::json::from_slice(&bytes).unwrap();
    (document, report.losses)
}

fn feature<'a>(document: &'a Value, name: &str) -> &'a Value {
    document["features"]
        .as_array()
        .unwrap()
        .iter()
        .find(|feature| feature["name"] == name)
        .unwrap_or_else(|| panic!("missing {name}"))
}

fn method_of(ir: &CadIr) -> Option<PatternMethod> {
    ir.design.features.iter().find_map(|feature| {
        if feature.name.as_deref() != Some("Pattern1") {
            return None;
        }
        let FeatureOperation::Pattern(pattern) = &feature.definition.operation else {
            return None;
        };
        let PatternSeeds::Features { method, .. } = &pattern.seeds else {
            return None;
        };
        method.clone()
    })
}

fn assert_chain(document: &Value) {
    assert_eq!(document["format"], "solidcraft/87");
    let features = document["features"].as_array().unwrap();
    assert_eq!(features.len(), FEATURES.len());
    assert!(features.iter().all(|feature| feature["type"] != "import"));
    assert_eq!(
        features
            .iter()
            .map(|feature| feature["name"].as_str().unwrap())
            .collect::<Vec<_>>(),
        FEATURES
    );
    let params = document["params"].as_array().unwrap();
    for name in [
        "plate_w",
        "plate_d",
        "plate_h",
        "split_x",
        "cut_x",
        "cut_y",
        "cut_w",
        "cut_d",
        "cut_depth",
        "pat_count",
        "pat_spacing",
        "b2_h",
    ] {
        assert!(params.iter().any(|param| param["name"] == name), "{name}");
    }
    assert_eq!(
        feature(document, "Extrude1")["extent"]["distance"],
        "plate_h"
    );
    assert_eq!(feature(document, "Extrude1")["operation"], "new_body");
    assert_eq!(feature(document, "Cut1")["extent"]["distance"], "cut_depth");
    assert_eq!(feature(document, "Cut1")["extent"]["direction"], "negative");
    assert_eq!(feature(document, "Cut1")["targets"], json!(["Body1"]));
    assert_eq!(feature(document, "Extrude2")["extent"]["distance"], "b2_h");
    assert_eq!(feature(document, "Extrude2")["operation"], "new_body");
    assert_eq!(
        feature(document, "SplitPlane")["plane"],
        json!({"type": "offset", "base": {"type": "origin", "name": "YZ"}, "distance": "split_x"})
    );
    let sketch = feature(document, "Sketch2");
    assert_eq!(sketch["plane"]["name"], "F2:top#[F4:split:+]");
    assert_eq!(sketch["plane"]["anchor"]["coordinates"], json!([0.0, 0.0]));
    let pattern = &feature(document, "Pattern1")["pattern"];
    assert_eq!(pattern["count1"], "pat_count");
    assert_eq!(pattern["spacing1"], "pat_spacing");
    assert_eq!(pattern["dir1"], json!([1.0, 0.0, 0.0]));
    assert!(pattern.get("dir2").is_none());
    let bound = |name: &str| {
        feature(document, name)["sketch"]["constraints"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|constraint| constraint["param"].as_str())
            .collect::<Vec<_>>()
    };
    assert!(bound("Sketch1").contains(&"plate_w") && bound("Sketch1").contains(&"plate_d"));
    for name in ["cut_x", "cut_y", "cut_w", "cut_d"] {
        assert!(bound("Sketch2").contains(&name), "{name}");
    }
}

fn split_side_inferred(losses: &[LossNote]) -> bool {
    losses.iter().any(|loss| {
        loss.code
            .to_string()
            .contains("history.split-side-inferred")
    })
}

fn no_error_loss(losses: &[LossNote]) {
    assert!(losses
        .iter()
        .all(|loss| { !matches!(loss.severity, Severity::Error | Severity::Blocking) }));
}

#[test]
fn split_face_pattern_writes_the_same_document_from_both_frontends() {
    let neutral = acceptance(false);
    let fusion = acceptance(true);
    assert_eq!(method_of(&neutral), Some(PatternMethod::Identical));
    assert_eq!(method_of(&fusion), Some(PatternMethod::Identical));
    let (neutral_document, neutral_losses) = encode(&neutral);
    let (fusion_document, fusion_losses) = encode(&fusion);
    assert_chain(&neutral_document);
    assert_chain(&fusion_document);
    assert_eq!(neutral_document, fusion_document);
    assert!(!split_side_inferred(&neutral_losses));
    assert!(split_side_inferred(&fusion_losses));
    no_error_loss(&neutral_losses);
    no_error_loss(&fusion_losses);
}

fn document(name: &str, features: &[Value]) -> Value {
    json!({
        "format": "solidcraft/87",
        "name": name,
        "units": "mm",
        "params": [],
        "features": features
    })
}

fn origin_plane(name: &str) -> Value {
    json!({"type": "origin", "name": name})
}

fn rectangle(id: u64, name: &str, plane: &Value, corners: [[f64; 2]; 4]) -> Value {
    json!({
        "id": id,
        "name": name,
        "suppressed": false,
        "type": "sketch",
        "plane": plane,
        "sketch": {
            "points": [
                {"id": "origin", "pos": [0.0, 0.0]},
                {"id": "p1", "pos": corners[0]},
                {"id": "p2", "pos": corners[1]},
                {"id": "p3", "pos": corners[2]},
                {"id": "p4", "pos": corners[3]}
            ],
            "curves": [
                {"id": "c1", "type": "line", "a": 1, "b": 2},
                {"id": "c2", "type": "line", "a": 2, "b": 3},
                {"id": "c3", "type": "line", "a": 3, "b": 4},
                {"id": "c4", "type": "line", "a": 4, "b": 1}
            ],
            "constraints": []
        }
    })
}

fn stepped_blind() -> Value {
    document(
        "step-blind",
        &[
            rectangle(
                1,
                "SketchBase",
                &origin_plane("XY"),
                [[0.0, 0.0], [80.0, 0.0], [80.0, 40.0], [0.0, 40.0]],
            ),
            json!({
                "id": 2, "name": "Base", "suppressed": false, "type": "extrude",
                "sketch": 1, "profiles": {"type": "all"}, "operation": "new_body",
                "extent": {"distance": "10 mm", "direction": "positive"}
            }),
            rectangle(
                3,
                "SketchPad",
                &origin_plane("XY"),
                [[0.0, 0.0], [40.0, 0.0], [40.0, 40.0], [0.0, 40.0]],
            ),
            json!({
                "id": 4, "name": "Pad", "suppressed": false, "type": "extrude",
                "sketch": 3, "profiles": {"type": "all"}, "operation": "join",
                "participants": ["Body1"],
                "extent": {"distance": "10 mm", "start_offset": "10 mm", "direction": "positive"}
            }),
            rectangle(
                5,
                "SketchCut",
                &json!({"type": "offset", "base": {"type": "origin", "name": "XY"}, "distance": "20 mm"}),
                [[6.0, 16.0], [14.0, 16.0], [14.0, 24.0], [6.0, 24.0]],
            ),
            json!({
                "id": 6, "name": "Cut1", "suppressed": false, "type": "extrude",
                "sketch": 5, "profiles": {"type": "all"}, "operation": "cut",
                "participants": ["Body1"],
                "extent": {"distance": "15 mm", "direction": "negative"}
            }),
            json!({
                "id": 7, "name": "Pattern1", "suppressed": false, "type": "pattern",
                "features": [6],
                "pattern": {"type": "rectangular", "dir1": [1.0, 0.0, 0.0], "count1": "2", "spacing1": "40 mm"}
            }),
        ],
    )
}

fn stepped_hole() -> Value {
    let mut value = stepped_blind();
    let features = value["features"].as_array_mut().unwrap();
    features.truncate(4);
    features.push(json!({
        "id": 5, "name": "Hole1", "suppressed": false, "type": "hole",
        "position": [10.0, 20.0, 20.0], "direction": [0.0, 0.0, -1.0],
        "diameter": "8", "depth": "15", "hole": {"type": "simple"}
    }));
    features.push(json!({
        "id": 6, "name": "Pattern1", "suppressed": false, "type": "pattern",
        "features": [5],
        "pattern": {"type": "rectangular", "dir1": [1.0, 0.0, 0.0], "count1": "2", "spacing1": "40 mm"}
    }));
    value
}

fn decoded_pattern(document: &Value) -> CadIr {
    let decoded = cadmpeg_codec_solidcraft::SolidcraftCodec
        .decode(
            &mut Cursor::new(serde_json::to_vec(document).unwrap()),
            &DecodeOptions {
                demand: cadmpeg_core::decode::DecodeDepth::Design.into(),
                ..DecodeOptions::default()
            },
        )
        .unwrap();
    let mut ir = decoded.into_parts().0;
    ir.source = None;
    ir
}

#[test]
fn pattern_methods_survive_a_source_free_cadir_round_trip() {
    let blind = decoded_pattern(&stepped_blind());
    let hole = decoded_pattern(&stepped_hole());
    assert_eq!(method_of(&blind), Some(PatternMethod::Identical));
    assert_eq!(
        method_of(&hole),
        Some(PatternMethod::Adjust {
            against: Some(AdjustAgainst::ModelBefore)
        })
    );
    encode(&blind);
    encode(&hole);
}

fn canonical(ir: &CadIr) -> String {
    let mut copy = ir.clone();
    copy.source = None;
    copy.to_canonical_json().unwrap()
}

#[test]
#[ignore = "emits CADIR when the SolidCraft verifier requests it"]
fn emit_split_face_cadir() {
    for (key, bytes) in [
        (
            "CADMPEG_SPLIT_FACE_CADIR_OUT",
            canonical(&acceptance(false)),
        ),
        (
            "CADMPEG_SPLIT_FACE_F3D_CADIR_OUT",
            canonical(&acceptance(true)),
        ),
        (
            "CADMPEG_PATTERN_IDENTICAL_CADIR_OUT",
            canonical(&decoded_pattern(&stepped_blind())),
        ),
        (
            "CADMPEG_PATTERN_HOLE_CADIR_OUT",
            canonical(&decoded_pattern(&stepped_hole())),
        ),
    ] {
        std::fs::write(std::env::var_os(key).unwrap(), bytes).unwrap();
    }
}
