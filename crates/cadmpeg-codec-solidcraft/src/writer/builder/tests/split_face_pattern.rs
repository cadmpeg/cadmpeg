// SPDX-License-Identifier: Apache-2.0
//! Regressions for nested split-face names, emitted plane frames, and body lineage.

use super::*;
use crate::test_support::{solidcraft_cli, without_assumed_joints};

fn yz_origin() -> PickTarget {
    PickTarget::Principal {
        entity: PrincipalEntity::YzPlane,
        container: None,
    }
}

fn neg_x() -> UnitVector3 {
    UnitVector3::new(cadmpeg_ir::math::Vector3::new(-1.0, 0.0, 0.0)).unwrap()
}

fn literal_length(millimetres: f64) -> Dimension<Length> {
    Dimension::Literal(Length::new(millimetres).expect("length"))
}

fn end_face() -> TopoName {
    TopoName::Generated {
        kind: NameKind::Face,
        feature: design::feature_id("Extrude1"),
        role: Some(GenerationRole::End),
        generator: None,
        index: None,
    }
}

fn split_of(feature: &str, side: SplitSide, from: TopoName) -> TopoName {
    TopoName::Split {
        feature: Some(design::feature_id(feature)),
        from: Box::new(from),
        piece: None,
        side: Some(side),
    }
}

pub(super) fn push_datum(
    ir: &mut CadIr,
    name: &str,
    input: ConstructionInput,
    resolved: PlaneValue,
) {
    design::push_feature(
        ir,
        name,
        FeatureOperation::Datum(Box::new(Datum::new(DatumElement::Plane(construction(
            vec![input],
            Some(resolved),
        ))))),
    );
}

fn push_face_split(ir: &mut CadIr, name: &str, plane: &str, face: TopoName, at: [f64; 3]) {
    let resolved = ir
        .design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some(plane))
        .and_then(|feature| match &feature.definition.operation {
            FeatureOperation::Datum(datum) => match &datum.element {
                DatumElement::Plane(plane) => plane.resolved.clone(),
                _ => None,
            },
            _ => None,
        })
        .expect("split datum");
    design::push_feature(
        ir,
        name,
        FeatureOperation::Split(Box::new(Split::new(SplitMode::ByTools {
            targets: Some(Selection::new(
                Anchor::Input,
                Picks::Named(
                    Members::new(vec![Picked {
                        witness: Some(witness_at(at)),
                        ..Picked::new(PickTarget::Entity(face))
                    }])
                    .unwrap(),
                ),
            )),
            tools: SplitTool::Plane(Box::new(construction(
                vec![plane_input(
                    Relation::Coincident,
                    PickTarget::Datum {
                        feature: design::feature_id(plane),
                        part: None,
                    },
                    None,
                    None,
                )],
                Some(resolved),
            ))),
            method: Some(SplitMethod::Intersect),
            kept: Some(Kept::All { form: None }),
        }))),
    );
}

pub(super) fn attach_sketch(ir: &mut CadIr, name: &str, face: TopoName, at: [f64; 3]) {
    let sketch = ir
        .design
        .sketches
        .iter_mut()
        .find(|sketch| sketch.id == design::sketch_id(name))
        .unwrap();
    let SketchPlane::Placed(plane) = &mut sketch.plane else {
        panic!("sketch plane");
    };
    plane.inputs = vec![plane_input(
        Relation::Coincident,
        PickTarget::Entity(face),
        None,
        None,
    )];
    let Some(InputReference::Picks(selection)) = &mut plane.inputs[0].reference else {
        panic!("sketch pick");
    };
    let Picks::Named(picks) = &mut selection.picks else {
        panic!("sketch picks");
    };
    let mut picks = picks.clone().into_vec();
    picks[0].witness = Some(witness_at(at));
    selection.picks = Picks::Named(Members::new(picks).unwrap());
}

fn model_face_names(label: &str, document: &Value) -> Option<Vec<(String, [f64; 3])>> {
    let cli = solidcraft_cli()?;
    let path = std::env::temp_dir().join(format!("solidcraft-{label}-{}.sc", std::process::id()));
    let script = std::env::temp_dir().join(format!(
        "solidcraft-{label}-script-{}.json",
        std::process::id()
    ));
    let report = std::env::temp_dir().join(format!(
        "solidcraft-{label}-faces-{}.json",
        std::process::id()
    ));
    std::fs::write(&path, serde_json::to_vec(document).unwrap()).unwrap();
    std::fs::write(
        &script,
        br#"[{"command":"model.faces","params":{"body":"Body1"}}]"#,
    )
    .unwrap();
    let output = std::process::Command::new(cli)
        .args([
            "run",
            &script.to_string_lossy(),
            "--in",
            &path.to_string_lossy(),
            "--results",
            "--json-out",
            &report.to_string_lossy(),
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{label} faces failed {}\n{}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    let raw: Value =
        cadmpeg_core::serde_erase::json::from_slice(&std::fs::read(&report).unwrap()).unwrap();
    let payload = raw.get("results").unwrap_or(&raw);
    let payload = payload
        .as_array()
        .and_then(|items| items.first())
        .unwrap_or(payload);
    Some(
        payload
            .get("faces")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|face| {
                let name = face.get("name")?.as_str()?.to_owned();
                let centroid = face.get("centroid")?.as_array()?;
                Some((
                    name,
                    [
                        centroid.first()?.as_f64()?,
                        centroid.get(1)?.as_f64()?,
                        centroid.get(2)?.as_f64()?,
                    ],
                ))
            })
            .collect(),
    )
}

fn source_free(document: &Value) -> Value {
    use cadmpeg_core::decode::DecodeDepth;
    use cadmpeg_ir::codec::write::Encoder;
    use cadmpeg_ir::codec::{Codec, DecodeOptions};
    let bytes = serde_json::to_vec(document).unwrap();
    let decoded = cadmpeg_test_support::EditableDecodeResult::from(
        crate::SolidcraftCodec
            .decode(
                &mut std::io::Cursor::new(bytes),
                &DecodeOptions {
                    demand: DecodeDepth::Design.into(),
                    ..DecodeOptions::default()
                },
            )
            .unwrap(),
    );
    assert_nested_split(decoded.ir());
    let plan = crate::test_support::encoder()
        .plan(EncodeInput::new(decoded.ir(), None).with_target(
            cadmpeg_ir::codec::write::target::TargetRequest::Explicit("solidcraft:json-v87"),
        ))
        .unwrap();
    let mut bytes = Vec::new();
    plan.write_to(&mut bytes).unwrap();
    cadmpeg_core::serde_erase::json::from_slice(&bytes).unwrap()
}

fn assert_nested_split(ir: &CadIr) {
    let mut found = false;
    for sketch in &ir.design.sketches {
        let SketchPlane::Placed(plane) = &sketch.plane else {
            continue;
        };
        for input in &plane.inputs {
            let Some(InputReference::Picks(selection)) = &input.reference else {
                continue;
            };
            let Picks::Named(picks) = &selection.picks else {
                continue;
            };
            for pick in picks.as_slice() {
                let PickTarget::Entity(TopoName::Split {
                    feature,
                    side,
                    from,
                    ..
                }) = &pick.target
                else {
                    continue;
                };
                let TopoName::Split {
                    feature: inner,
                    side: inner_side,
                    from,
                    ..
                } = from.as_ref()
                else {
                    continue;
                };
                let TopoName::Generated { role, .. } = from.as_ref() else {
                    continue;
                };
                assert_eq!(*role, Some(GenerationRole::End));
                let outer_id = feature.as_ref().unwrap().as_str();
                let inner_id = inner.as_ref().unwrap().as_str();
                assert!(
                    (outer_id.ends_with("#6")
                        && *side == Some(SplitSide::Negative)
                        && inner_id.ends_with("#4")
                        && *inner_side == Some(SplitSide::Positive))
                        || (outer_id.ends_with("#10")
                            && *side == Some(SplitSide::Negative)
                            && inner_id.ends_with("#4")
                            && *inner_side == Some(SplitSide::Positive)),
                    "outer {outer_id} {side:?} inner {inner_id} {inner_side:?}"
                );
                found = true;
            }
        }
    }
    assert!(found, "decoded sketch has no chronological split face");
}

fn plate(corners: &[[f64; 2]]) -> CadIr {
    let mut ir = design::cube();
    design::push_sketch(
        &mut ir,
        "Sketch1",
        design::frame(UnitVector3::Z_AXIS),
        design::polygon(corners),
    );
    design::push_extrusion(&mut ir, "Extrude1", "Sketch1", Boolean::NewBody, 10.0);
    ir
}

fn nested_band(fillers: usize) -> (CadIr, &'static str) {
    let mut ir = plate(&[[0.0, 0.0], [40.0, 0.0], [40.0, 30.0], [0.0, 30.0]]);
    push_datum(
        &mut ir,
        "SplitPlane",
        plane_input(
            Relation::Offset,
            xz_origin(),
            Some(ScalarDimension::Length(literal_length(10.0))),
            None,
        ),
        plane_value([0.0, 10.0, 0.0], UnitVector3::Y_AXIS, UnitVector3::X_AXIS),
    );
    push_face_split(
        &mut ir,
        "SplitFace1",
        "SplitPlane",
        end_face(),
        [20.0, 15.0, 10.0],
    );
    for index in 0..fillers {
        push_datum(
            &mut ir,
            &format!("Fill{index}"),
            plane_input(
                Relation::Coincident,
                PickTarget::Principal {
                    entity: PrincipalEntity::XyPlane,
                    container: None,
                },
                None,
                None,
            ),
            plane_value([0.0, 0.0, 0.0], UnitVector3::Z_AXIS, UnitVector3::X_AXIS),
        );
    }
    push_datum(
        &mut ir,
        "SplitPlane2",
        plane_input(
            Relation::Offset,
            xz_origin(),
            Some(ScalarDimension::Length(literal_length(20.0))),
            None,
        ),
        plane_value([0.0, 20.0, 0.0], UnitVector3::Y_AXIS, UnitVector3::X_AXIS),
    );
    push_face_split(
        &mut ir,
        "SplitFace2",
        "SplitPlane2",
        split_of("SplitFace1", SplitSide::Positive, end_face()),
        [20.0, 25.0, 10.0],
    );
    design::push_sketch(
        &mut ir,
        "Sketch2",
        FrameValue {
            origin: point3(20.0, 15.0, 10.0),
            x_axis: UnitVector3::X_AXIS,
            y_axis: UnitVector3::Y_AXIS,
            z_axis: UnitVector3::Z_AXIS,
        },
        design::polygon(&[[-2.0, -2.0], [2.0, -2.0], [2.0, 2.0], [-2.0, 2.0]]),
    );
    let piece = split_of(
        "SplitFace2",
        SplitSide::Negative,
        split_of("SplitFace1", SplitSide::Positive, end_face()),
    );
    attach_sketch(&mut ir, "Sketch2", piece, [20.0, 15.0, 10.0]);
    let name = if fillers == 0 {
        "F2:top#[F4:split:+,F6:split:-]"
    } else {
        "F2:top#[F10:split:-,F4:split:+]"
    };
    (ir, name)
}

#[test]
fn nested_split_names_follow_timeline_order_through_a_source_free_round_trip() {
    for (label, fillers) in [("f4-f6", 0), ("f4-f10", 4)] {
        let (ir, piece) = nested_band(fillers);
        let (output, _, imported, _, losses) = document(&ir, Encoding::Json, None).unwrap();
        assert!(!imported);
        let losses = without_assumed_joints(losses);
        assert!(losses.is_empty(), "{losses:?}");
        assert_eq!(feature(&output, "Sketch2")["plane"]["name"], piece);
        eval_cli(label, &output);
        if let Some(faces) = model_face_names(label, &output) {
            assert!(
                faces.iter().any(|(name, _)| name == piece),
                "{label} missing {piece}"
            );
        }
        let again = source_free(&output);
        assert!(again["features"]
            .as_array()
            .unwrap()
            .iter()
            .all(|feature| feature["type"] != "import"));
        assert_eq!(feature(&again, "Sketch2")["plane"]["name"], piece);
    }
}

#[test]
fn a_reversed_offset_normal_flips_the_emitted_plane_and_the_split_side() {
    let mut ir = plate(&[[-30.0, 0.0], [10.0, 0.0], [10.0, 20.0], [-30.0, 20.0]]);
    let distance = design::push_length::<Length>(&mut ir, "SplitPlane", "gap", 10.0);
    push_datum(
        &mut ir,
        "SplitPlane",
        plane_input(
            Relation::Offset,
            yz_origin(),
            Some(ScalarDimension::Length(distance)),
            Some(true),
        ),
        plane_value([-10.0, 0.0, 0.0], neg_x(), UnitVector3::Y_AXIS),
    );
    push_face_split(
        &mut ir,
        "SplitFace1",
        "SplitPlane",
        end_face(),
        [0.0, 10.0, 10.0],
    );
    design::push_sketch(
        &mut ir,
        "Sketch2",
        FrameValue {
            origin: point3(-20.0, 10.0, 10.0),
            x_axis: UnitVector3::X_AXIS,
            y_axis: UnitVector3::Y_AXIS,
            z_axis: UnitVector3::Z_AXIS,
        },
        design::polygon(&[[-2.0, -2.0], [2.0, -2.0], [2.0, 2.0], [-2.0, 2.0]]),
    );
    attach_sketch(
        &mut ir,
        "Sketch2",
        split_name("SplitFace1", None, Some(1)),
        [-20.0, 10.0, 10.0],
    );
    let (output, _, _, _, losses) = document(&ir, Encoding::Json, None).unwrap();
    let losses = without_assumed_joints(losses);
    assert_eq!(losses.len(), 1);
    assert_eq!(
        feature(&output, "SplitPlane")["plane"],
        json!({
            "type": "flipped",
            "base": {
                "type": "offset",
                "base": {"type": "origin", "name": "YZ"},
                "distance": "-(gap)"
            }
        })
    );
    assert_eq!(
        feature(&output, "Sketch2")["plane"]["name"],
        "F2:top#[F4:split:+]"
    );
    if let Some(faces) = model_face_names("reversed-offset", &output) {
        let positive = faces
            .iter()
            .find(|(name, _)| name == "F2:top#[F4:split:+]")
            .expect("positive piece");
        assert!((positive.1[0] + 20.0).abs() < 1.0e-6, "{positive:?}");
    }
    eval_cli("reversed-offset", &output);

    let mut ir = design::cube();
    let distance = design::push_length::<Length>(&mut ir, "Plane", "gap", 10.0);
    push_datum(
        &mut ir,
        "Plane",
        plane_input(
            Relation::Offset,
            yz_origin(),
            Some(ScalarDimension::Length(distance)),
            None,
        ),
        plane_value([-10.0, 0.0, 0.0], UnitVector3::X_AXIS, UnitVector3::Y_AXIS),
    );
    assert!(refusal(document(&ir, Encoding::Json, None)).contains("not on the emitted plane"));
}

#[test]
fn a_sketch_on_a_datum_keeps_the_emitted_solidcraft_basis() {
    let mut ir = design::cube();
    let distance = design::push_length::<Length>(&mut ir, "DatumXZ", "lift", 10.0);
    push_datum(
        &mut ir,
        "DatumXZ",
        plane_input(
            Relation::Offset,
            xz_origin(),
            Some(ScalarDimension::Length(distance)),
            None,
        ),
        plane_value([0.0, 10.0, 0.0], UnitVector3::Y_AXIS, UnitVector3::Z_AXIS),
    );
    let frame = FrameValue {
        origin: point3(0.0, 10.0, 0.0),
        x_axis: UnitVector3::Z_AXIS,
        y_axis: UnitVector3::X_AXIS,
        z_axis: UnitVector3::Y_AXIS,
    };
    design::push_sketch(
        &mut ir,
        "Sketch1",
        frame,
        design::polygon(&[[0.0, 0.0], [20.0, 0.0], [20.0, 5.0], [0.0, 5.0]]),
    );
    let sketch = ir
        .design
        .sketches
        .iter_mut()
        .find(|sketch| sketch.id == design::sketch_id("Sketch1"))
        .unwrap();
    let SketchPlane::Placed(plane) = &mut sketch.plane else {
        panic!("sketch plane");
    };
    plane.inputs = vec![plane_input(
        Relation::Coincident,
        PickTarget::Datum {
            feature: design::feature_id("DatumXZ"),
            part: None,
        },
        None,
        None,
    )];
    design::push_extrusion(&mut ir, "Boss", "Sketch1", Boolean::NewBody, 10.0);
    let (output, _, imported, _, losses) = document(&ir, Encoding::Json, None).unwrap();
    assert!(!imported);
    let losses = without_assumed_joints(losses);
    assert_eq!(
        losses
            .iter()
            .map(|loss| loss.code.to_string())
            .collect::<Vec<_>>(),
        ["solidcraft/writer.datum-frame-adjusted"]
    );
    assert_eq!(feature(&output, "DatumXZ")["plane"]["type"], "offset");
    assert_eq!(
        feature(&output, "Sketch1")["plane"],
        json!({"type": "placed", "origin": ["0 mm", "lift", "0 mm"],
            "x_dir": [0.0, 0.0, 1.0], "y_dir": [1.0, 0.0, 0.0]})
    );
    if let Some(report) = eval_cli("datum-xz-basis", &output) {
        let bbox = &report["bodies"][0]["bbox"];
        assert_eq!(bbox["min"], json!([0.0, 10.0, 0.0]));
        assert_eq!(bbox["max"], json!([5.0, 20.0, 20.0]));
    }
}

#[test]
fn datum_frame_readback_reports_adjusted_x_axis_and_in_plane_origin() {
    let mut ir = design::cube();
    let distance = design::push_length::<Length>(&mut ir, "Datum1", "lift", 10.0);
    push_datum(
        &mut ir,
        "Datum1",
        plane_input(
            Relation::Offset,
            xz_origin(),
            Some(ScalarDimension::Length(distance)),
            None,
        ),
        plane_value([5.0, 10.0, 0.0], UnitVector3::Y_AXIS, UnitVector3::Z_AXIS),
    );
    push_datum(
        &mut ir,
        "Datum2",
        plane_input(
            Relation::Coincident,
            PickTarget::Datum {
                feature: design::feature_id("Datum1"),
                part: None,
            },
            None,
            None,
        ),
        plane_value([0.0, 10.0, 0.0], UnitVector3::Y_AXIS, UnitVector3::X_AXIS),
    );
    design::push_sketch(
        &mut ir,
        "Sketch1",
        FrameValue {
            origin: point3(0.0, 10.0, 0.0),
            x_axis: UnitVector3::Z_AXIS,
            y_axis: UnitVector3::X_AXIS,
            z_axis: UnitVector3::Y_AXIS,
        },
        design::polygon(&[[0.0, 0.0], [10.0, 0.0], [10.0, 5.0], [0.0, 5.0]]),
    );
    let sketch = ir
        .design
        .sketches
        .iter_mut()
        .find(|s| s.id == design::sketch_id("Sketch1"))
        .unwrap();
    let SketchPlane::Placed(plane) = &mut sketch.plane else {
        panic!("sketch plane");
    };
    plane.inputs = vec![plane_input(
        Relation::Coincident,
        PickTarget::Datum {
            feature: design::feature_id("Datum1"),
            part: None,
        },
        None,
        None,
    )];
    let (output, _, imported, _, losses) = document(&ir, Encoding::Json, None).unwrap();
    assert!(!imported);
    let adjusted: Vec<_> = losses
        .iter()
        .filter(|loss| loss.code == SolidcraftLossCode::WriterDatumFrameAdjusted.kind())
        .collect();
    assert_eq!(adjusted.len(), 1, "{losses:?}");
    assert!(adjusted[0].message.contains("x_axis"), "{adjusted:?}");
    assert!(
        adjusted[0].message.contains("in-plane origin"),
        "{adjusted:?}"
    );
    let round_trip = crate::test_support::design_ir(&output);
    let datum1 = round_trip
        .design
        .features
        .iter()
        .find(|f| f.name.as_deref() == Some("Datum1"))
        .unwrap();
    let FeatureOperation::Datum(d1) = &datum1.definition.operation else {
        panic!("datum1");
    };
    let cadmpeg_ir::design::ops::datum::DatumElement::Plane(p1) = &d1.element else {
        panic!("plane1");
    };
    let r1 = p1.resolved.as_ref().unwrap();
    assert_eq!(r1.x_axis, UnitVector3::X_AXIS);
    assert_eq!(r1.origin.get().x, 0.0);
    let datum2 = round_trip
        .design
        .features
        .iter()
        .find(|f| f.name.as_deref() == Some("Datum2"))
        .unwrap();
    let FeatureOperation::Datum(d2) = &datum2.definition.operation else {
        panic!("datum2");
    };
    let cadmpeg_ir::design::ops::datum::DatumElement::Plane(p2) = &d2.element else {
        panic!("plane2");
    };
    assert_eq!(p2.resolved.as_ref().unwrap().x_axis, UnitVector3::X_AXIS);
    assert_eq!(feature(&output, "Sketch1")["plane"]["type"], "placed");
}

fn second_plate(ir: &mut CadIr) {
    design::push_sketch(
        ir,
        "SketchB",
        design::frame(UnitVector3::Z_AXIS),
        design::polygon(&[[40.0, 0.0], [60.0, 0.0], [60.0, 20.0], [40.0, 20.0]]),
    );
    design::push_extrusion(ir, "Extrude2", "SketchB", Boolean::NewBody, 10.0);
}

fn untargeted_cut(ir: &mut CadIr, name: &str, sketch: &str) {
    let cut = design::extrusion(
        design::sketch_id(sketch),
        Boolean::Apply {
            op: BooleanOp::Cut,
            targets: None,
        },
        2.0,
    );
    design::push_feature(ir, name, FeatureOperation::Extrude(Box::new(cut)));
}

pub(super) fn body_pattern(seed: &str, join: bool) -> FeatureOperation {
    use cadmpeg_ir::design::ops::body::{Pattern, PatternInstances, PatternSeeds};
    FeatureOperation::Pattern(Box::new(Pattern::new(
        PatternSeeds::Bodies {
            bodies: design::picked(PickTarget::FeatureResult(design::feature_id(seed))),
            join: Some(join),
        },
        x_layout(Dimension::Literal(2), literal_length(30.0)),
        PatternInstances::Implicit(Vec::new()),
    )))
}

#[test]
fn an_untargeted_edit_refuses_when_a_sealed_body_is_still_active() {
    let mut ir = plate(&[[0.0, 0.0], [20.0, 0.0], [20.0, 20.0], [0.0, 20.0]]);
    second_plate(&mut ir);
    design::push_sketch(
        &mut ir,
        "SketchC",
        design::frame(UnitVector3::Z_AXIS),
        design::polygon(&[[2.0, 2.0], [6.0, 2.0], [6.0, 6.0], [2.0, 6.0]]),
    );
    cut_of(&mut ir, "Cut1", "SketchC", "Extrude1", 2.0);
    design::push_feature(
        &mut ir,
        "Pattern1",
        rectangular("Cut1", Dimension::Literal(2), 8.0),
    );
    design::push_sketch(
        &mut ir,
        "SketchD",
        design::frame(UnitVector3::Z_AXIS),
        design::polygon(&[[8.0, 8.0], [12.0, 8.0], [12.0, 12.0], [8.0, 12.0]]),
    );
    untargeted_cut(&mut ir, "Cut2", "SketchD");
    let reason = refusal(document(&ir, Encoding::Json, None));
    assert!(reason.contains("untargeted"), "{reason}");
}

#[test]
fn patterning_an_untargeted_cut_seals_every_active_body() {
    let mut ir = plate(&[[0.0, 0.0], [40.0, 0.0], [40.0, 20.0], [0.0, 20.0]]);
    design::push_sketch(
        &mut ir,
        "SketchC",
        design::frame(UnitVector3::Z_AXIS),
        design::polygon(&[[4.0, 4.0], [12.0, 4.0], [12.0, 12.0], [4.0, 12.0]]),
    );
    untargeted_cut(&mut ir, "Cut1", "SketchC");
    let (output, _, _, _, _) = document(&ir, Encoding::Json, None).unwrap();
    assert!(feature(&output, "Cut1").get("targets").is_none());
    second_plate(&mut ir);
    design::push_feature(
        &mut ir,
        "Pattern1",
        rectangular("Cut1", Dimension::Literal(2), 16.0),
    );
    design::push_sketch(
        &mut ir,
        "SketchD",
        design::frame(UnitVector3::Z_AXIS),
        design::polygon(&[[44.0, 4.0], [48.0, 4.0], [48.0, 8.0], [44.0, 8.0]]),
    );
    cut_of(&mut ir, "Cut2", "SketchD", "Extrude2", 2.0);
    let reason = refusal(document(&ir, Encoding::Json, None));
    assert!(reason.contains("Body2"), "{reason}");
    assert!(reason.contains("unavailable"), "{reason}");
}

#[test]
fn a_pattern_that_allocates_bodies_refuses_a_later_single_body_fallback() {
    let mut bodies = plate(&[[0.0, 0.0], [20.0, 0.0], [20.0, 20.0], [0.0, 20.0]]);
    design::push_feature(&mut bodies, "Pattern1", body_pattern("Extrude1", false));
    design::push_sketch(
        &mut bodies,
        "SketchC",
        design::frame(UnitVector3::Z_AXIS),
        design::polygon(&[[2.0, 2.0], [6.0, 2.0], [6.0, 6.0], [2.0, 6.0]]),
    );
    untargeted_cut(&mut bodies, "Cut1", "SketchC");
    let bodies = refusal(document(&bodies, Encoding::Json, None));
    assert!(bodies.contains("untracked"), "{bodies}");

    let mut features = plate(&[[0.0, 0.0], [20.0, 0.0], [20.0, 20.0], [0.0, 20.0]]);
    design::push_feature(
        &mut features,
        "Pattern1",
        rectangular("Extrude1", Dimension::Literal(2), 30.0),
    );
    design::push_sketch(
        &mut features,
        "SketchC",
        design::frame(UnitVector3::Z_AXIS),
        design::polygon(&[[2.0, 2.0], [6.0, 2.0], [6.0, 6.0], [2.0, 6.0]]),
    );
    let cut = design::extrusion(
        design::sketch_id("SketchC"),
        Boolean::Apply {
            op: BooleanOp::Cut,
            targets: Some(Targets::Selected(design::picked(PickTarget::Native {
                within: None,
            }))),
        },
        2.0,
    );
    design::push_feature(
        &mut features,
        "Cut1",
        FeatureOperation::Extrude(Box::new(cut)),
    );
    let features = refusal(document(&features, Encoding::Json, None));
    assert!(features.contains("untracked"), "{features}");
}
