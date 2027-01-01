// SPDX-License-Identifier: Apache-2.0
//! Lower sketch revolutions.

use super::lower::Lineage;
use crate::history::{self, PROFILE_ON_AXIS_MM};
use cadmpeg_core::{json, CodecError};
use cadmpeg_ir::design::construction::{kinds, Construction, InputReference};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::ops::sketch::{Sketch, SketchPlane};
use cadmpeg_ir::design::ops::swept::Revolve;
use cadmpeg_ir::design::options::{BodyForm, LoopNesting, SymmetricMeasure};
use cadmpeg_ir::design::regions::linear_form::{LinearForm, Side};
use cadmpeg_ir::design::regions::Arrangement;
use cadmpeg_ir::design::selection::{PickTarget, Picks, PrincipalEntity};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::Angle;
use serde_json::Value;

fn refuse(message: &str) -> CodecError {
    CodecError::NotImplemented(format!("SolidCraft revolve {message}"))
}

fn frame(sketch: &Sketch) -> Result<&cadmpeg_ir::design::construction::FrameValue, CodecError> {
    let SketchPlane::Placed(plane) = &sketch.plane else {
        return Err(refuse("sketch has no plane"));
    };
    plane
        .resolved
        .as_ref()
        .ok_or_else(|| refuse("sketch frame is unresolved"))
}

fn world_point(frame: &cadmpeg_ir::design::construction::FrameValue, p: [f64; 2]) -> Point3 {
    frame
        .origin
        .get()
        .translated(Vector3::from(frame.x_axis), p[0])
        .translated(Vector3::from(frame.y_axis), p[1])
}

fn turns_from_normal(
    ir: &CadIr,
    sketch: &Sketch,
    revolve: &Revolve,
    origin: Point3,
    axis: Vector3,
) -> Result<bool, CodecError> {
    let toward_normal = LinearForm::toward_normal(frame(sketch)?, origin, axis);
    let arrangement = Arrangement::new(&ir.design.sketch_entities, &sketch.id).map_err(refuse)?;
    let faces = arrangement.faces().map_err(refuse)?;
    let taken = if revolve.loops == Some(LoopNesting::EveryLevel) {
        vec![(0..faces.faces().len()).collect()]
    } else {
        arrangement
            .taken_in(&revolve.profile, sketch)
            .map_err(refuse)?
    };
    let entities: std::collections::BTreeMap<_, _> = ir
        .design
        .sketch_entities
        .iter()
        .rev()
        .map(|e| (&e.id, e))
        .collect();
    let mut ranges = Vec::new();
    for index in taken.into_iter().flatten() {
        let face = faces
            .faces()
            .get(index)
            .ok_or_else(|| refuse("profile region is invalid"))?;
        for usage in &face.outer {
            if usage.fragment.is_some() {
                continue;
            }
            let entity = entities
                .get(&usage.entity)
                .copied()
                .ok_or_else(|| refuse("profile entity is missing"))?;
            let geometry = entity.definition.solved_curve();
            ranges.extend(geometry.and_then(|curve| toward_normal.range(curve)));
        }
    }
    if ranges
        .iter()
        .all(|range| Side::of(*range, PROFILE_ON_AXIS_MM) == Side::On)
    {
        return Err(refuse("profile has no usable point off the axis"));
    }
    Ok(history::turns_from_normal(&ranges))
}

struct LoweredAxis {
    record: Value,
    origin: Point3,
    direction: Vector3,
}

/// The axis at its stored value. That value states the final direction, after
/// the reversal of an input and the later steps.
fn stored_axis(construction: &Construction<kinds::Axis>) -> Option<LoweredAxis> {
    let axis = construction.resolved.as_ref()?;
    let origin = axis.origin.get();
    let direction = Vector3::from(axis.direction);
    Some(LoweredAxis {
        record: json!({
            "type": "line",
            "origin": [origin.x, origin.y, origin.z],
            "dir": [direction.x, direction.y, direction.z],
        }),
        origin,
        direction,
    })
}

/// The axis by the one element that its input picks. `flipped` states that the
/// later steps reverse it.
fn picked_axis(
    ir: &CadIr,
    lineage: &Lineage,
    sketch: &Sketch,
    construction: &Construction<kinds::Axis>,
    flipped: bool,
) -> Result<LoweredAxis, CodecError> {
    let [input] = construction.inputs.as_slice() else {
        return Err(refuse("has unsupported axis construction"));
    };
    if input.value.is_some() {
        return Err(refuse("has unsupported axis input"));
    }
    let Some(InputReference::Picks(selection)) = &input.reference else {
        return Err(refuse("has unsupported axis reference"));
    };
    let Picks::Named(picks) = &selection.picks else {
        return Err(refuse("has unsupported axis selection"));
    };
    let [pick] = picks.as_slice() else {
        return Err(refuse("has unsupported axis selection"));
    };
    let (record, origin, direction) = match &pick.target {
        PickTarget::Principal {
            entity,
            container: None,
        } => {
            let (name, dir) = match entity {
                PrincipalEntity::XAxis => ("X", Vector3::new(1.0, 0.0, 0.0)),
                PrincipalEntity::YAxis => ("Y", Vector3::new(0.0, 1.0, 0.0)),
                PrincipalEntity::ZAxis => ("Z", Vector3::new(0.0, 0.0, 1.0)),
                _ => return Err(refuse("has unsupported axis")),
            };
            (
                json!({"type":"world", "axis": name}),
                Point3::new(0.0, 0.0, 0.0),
                dir,
            )
        }
        PickTarget::SketchFrame {
            sketch: axis_sketch,
            entity,
        } if *axis_sketch == sketch.id => {
            let f = frame(sketch)?;
            let (name, dir) = match entity {
                PrincipalEntity::XAxis => ("x", Vector3::from(f.x_axis)),
                PrincipalEntity::YAxis => ("y", Vector3::from(f.y_axis)),
                _ => return Err(refuse("has unsupported axis")),
            };
            (
                json!({"type":"sketch_axis", "axis": name}),
                f.origin.get(),
                dir,
            )
        }
        PickTarget::SketchEntity(entity) => {
            let entity_data = ir
                .design
                .sketch_entities
                .iter()
                .find(|item| &item.id == entity)
                .ok_or_else(|| refuse("axis entity is missing"))?;
            let axis_sketch = ir
                .design
                .sketches
                .iter()
                .find(|item| item.id == entity_data.sketch)
                .ok_or_else(|| refuse("axis sketch is missing"))?;
            let axis_sketch_id = lineage
                .features
                .get(&axis_sketch.owner)
                .ok_or_else(|| refuse("axis sketch has not been written"))?;
            let curve = lineage
                .sketches
                .get(&axis_sketch.id)
                .and_then(|map| map.0.get(entity))
                .and_then(|entry| entry.curve_id.as_ref())
                .ok_or_else(|| refuse("axis curve has not been written"))?;
            let geometry = entity_data.definition.solved_curve();
            let Some([a, b]) = geometry.and_then(super::sketch::line_points) else {
                return Err(refuse("axis curve is not a line"));
            };
            let f = frame(axis_sketch)?;
            let origin = world_point(f, a);
            let dir = world_point(f, b)
                .vector_from(origin)
                .unit()
                .ok_or_else(|| refuse("axis line is degenerate"))?;
            (
                json!({"type":"sketch_line", "curve":curve, "sketch":axis_sketch_id}),
                origin,
                dir,
            )
        }
        _ => return Err(refuse("has unsupported axis")),
    };
    let reversed = flipped ^ input.reversed.unwrap_or(false);
    Ok(LoweredAxis {
        record,
        origin,
        direction: direction.scale(if reversed { -1.0 } else { 1.0 }),
    })
}

pub(super) fn record(
    ir: &CadIr,
    lineage: &Lineage,
    revolve: &Revolve,
    feature: &FeatureId,
    id: u64,
    name: &str,
    suppressed: bool,
) -> Result<Value, CodecError> {
    if revolve.fit.is_some() || !matches!(revolve.output.body, None | Some(BodyForm::Solid)) {
        return Err(refuse("has unsupported options"));
    }
    let (sketch, sketch_id, profiles) =
        super::extrude::profile(ir, lineage, &revolve.profile, revolve.loops)?;
    let construction = revolve.axis.as_ref().ok_or_else(|| refuse("has no axis"))?;
    let flipped = super::planes::literal_flip(&construction.after)
        .ok_or_else(|| refuse("has unsupported axis steps"))?;
    let (axis, severed) = if construction.inputs.is_empty() {
        let axis = stored_axis(construction).ok_or_else(|| refuse("axis is unresolved"))?;
        (axis, false)
    } else {
        match picked_axis(ir, lineage, sketch, construction, flipped) {
            Ok(axis) => (axis, false),
            Err(reason) => {
                let stored = stored_axis(construction);
                let stored = stored.filter(|_| construction.resolved_in.is_empty());
                (stored.ok_or(reason)?, true)
            }
        }
    };
    let sign_reversed = turns_from_normal(ir, sketch, revolve, axis.origin, axis.direction)?;
    let negative_sense = |value| {
        let turn = ir.dimension_value(value).ok().flatten().map(Angle::get);
        if turn.is_some_and(|turn| turn < 0.0) {
            -1.0
        } else {
            1.0
        }
    };
    let angle = |value| {
        super::expr::dimension(Some(value), &lineage.parameters, Angle::get, " rad").map(|text| {
            if sign_reversed {
                format!("-({text})")
            } else {
                text
            }
        })
    };
    let mut result = json!({"id":id,"name":name,"suppressed":suppressed,"type":"revolve","sketch":sketch_id,"profiles":profiles,"axis":axis.record,"operation":super::extrude::operation(revolve.output.boolean.as_ref())?});
    let check_turn = |value, sides: f64| {
        let turn = ir.dimension_value(value).ok().flatten().map(Angle::get);
        if turn.is_some_and(|turn| history::stated_turn(sides * turn).is_none()) {
            return Err(refuse("has an angle outside one turn"));
        }
        Ok(())
    };
    match &revolve.span {
        Some(Span::Between { start, end }) if matches!(start.as_ref(), Limit::AtOrigin) => {
            match end.as_ref() {
                Limit::ThroughAll => {
                    result["angle"] = json!(if sign_reversed { "-360 deg" } else { "360 deg" });
                }
                Limit::Amount(value) => {
                    // The reader takes a negative one-sided angle as the other sense.
                    check_turn(value, negative_sense(value))?;
                    result["angle"] = json!(angle(value)?);
                }
                _ => return Err(refuse("has unsupported span")),
            }
        }
        Some(Span::Between { start, end }) => match (start.as_ref(), end.as_ref()) {
            (Limit::Amount(second), Limit::Amount(first)) => {
                check_turn(second, 1.0)?;
                check_turn(first, 1.0)?;
                let (first, second) = if sign_reversed {
                    (second, first)
                } else {
                    (first, second)
                };
                let dimension = |value| {
                    super::expr::dimension(Some(value), &lineage.parameters, Angle::get, " rad")
                };
                result["angle"] = json!(dimension(first)?);
                result["angle2"] = json!(dimension(second)?);
            }
            _ => return Err(refuse("has unsupported span")),
        },
        Some(Span::Symmetric {
            amount: Some(value),
            measure: Some(measure),
            limit: None,
        }) => {
            let sides = if *measure == SymmetricMeasure::PerSide {
                2.0
            } else {
                1.0
            };
            check_turn(value, sides * negative_sense(value))?;
            let text = angle(value)?;
            result["angle"] = json!(if *measure == SymmetricMeasure::PerSide {
                format!("2 * ({text})")
            } else {
                text
            });
            result["symmetric"] = json!(true);
        }
        _ => return Err(refuse("has unsupported span")),
    }
    super::extrude::set_targets(&mut result, lineage, revolve.output.boolean.as_ref())?;
    if severed {
        lineage.losses.borrow_mut().push(
            crate::loss::SolidcraftLossCode::WriterRevolveAxisBaked.note(format!(
                "revolve {feature} keeps its stored axis; the link to the {} is not written",
                construction.link_names().join(", the ")
            )),
        );
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::loss::SolidcraftLossCode;
    use cadmpeg_ir::design::construction::{AxisValue, ConstructionInput, PostStep};
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::feature::FeatureOperation;
    use cadmpeg_ir::design::ids::ConfigurationId;
    use cadmpeg_ir::design::names::{NameKind, TopoName};
    use cadmpeg_ir::design::selection::{Anchor, BoundaryUse, Selection, SketchRegion};
    use cadmpeg_ir::scalar::{FinitePoint3, UnitVector3};
    use cadmpeg_test_support::design;

    /// A revolve of a rectangle about a free line, with its sketch written.
    fn lowered_revolve() -> (
        serde_json::Value,
        CadIr,
        super::super::lower::Lineage,
        Revolve,
    ) {
        let doc = json!({
            "format": "solidcraft/87",
            "name": "Rev",
            "units": "mm",
            "params": [],
            "features": [
                cadmpeg_test_support::solidcraft::rectangle(
                    1,
                    "Sketch",
                    &json!({"type": "origin", "name": "XY"}),
                    [[2.0, 0.0], [5.0, 0.0], [5.0, 3.0], [2.0, 3.0]],
                ),
                {
                    "id": 2,
                    "name": "Rev1",
                    "type": "revolve",
                    "sketch": 1,
                    "profiles": {"type": "all"},
                    "axis": {"type": "world", "axis": "Y"},
                    "angle": "90 deg",
                    "operation": "new_body"
                }
            ]
        });
        let ir = crate::test_support::design_ir(&doc);
        let mut lowered = super::super::lower::lower(&ir).unwrap();
        let sketch = &ir.design.sketches[0];
        let (_, entities) = super::super::sketch::record(
            &super::super::sketch::SketchSource::new(&ir),
            &sketch.id,
            lowered.features[0].id,
            "Sketch",
            false,
            false,
            &lowered.lineage,
        )
        .unwrap();
        lowered.lineage.sketches.insert(sketch.id.clone(), entities);
        let FeatureOperation::Revolve(rev) = &lowered.features[1].feature.definition.operation
        else {
            panic!("revolve");
        };
        let mut rev = rev.as_ref().clone();
        rev.axis = Some(Construction::new(
            vec![],
            Some(AxisValue {
                origin: FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).unwrap(),
                direction: UnitVector3::Y_AXIS,
            }),
        ));
        (doc, ir, lowered.lineage, rev)
    }

    fn lower(ir: &CadIr, lineage: &Lineage, revolve: &Revolve) -> Result<Value, CodecError> {
        let feature = design::feature_id("Rev1");
        record(ir, lineage, revolve, &feature, 2, "Rev1", false)
    }

    fn on(target: PickTarget) -> ConstructionInput {
        ConstructionInput::coincident(design::picked(target))
    }

    fn edge() -> ConstructionInput {
        on(PickTarget::Entity(TopoName::Generated {
            kind: NameKind::Edge,
            feature: design::feature_id("Block"),
            role: None,
            generator: None,
            index: None,
        }))
    }

    fn principal(entity: PrincipalEntity) -> ConstructionInput {
        on(PickTarget::Principal {
            entity,
            container: None,
        })
    }

    /// The line along +Y through (`x`, 7, 0).
    fn along_y(x: f64) -> AxisValue {
        AxisValue {
            origin: FinitePoint3::new(Point3::new(x, 7.0, 0.0)).unwrap(),
            direction: UnitVector3::Y_AXIS,
        }
    }

    fn axis_reports(lineage: &Lineage) -> Vec<String> {
        let baked = SolidcraftLossCode::WriterRevolveAxisBaked.kind();
        let losses = lineage.losses.borrow();
        let baked = losses.iter().filter(|loss| loss.code == baked);
        baked.map(|loss| loss.message.clone()).collect()
    }

    #[test]
    fn an_axis_input_without_a_form_keeps_the_stored_line() {
        let (_, mut ir, lineage, mut rev) = lowered_revolve();
        let mut unwritten = ir.design.sketches[0].clone();
        let mut line = ir
            .design
            .sketch_entities
            .iter()
            .find(|entity| {
                let geometry = entity.definition.solved_curve();
                geometry
                    .and_then(super::super::sketch::line_points)
                    .is_some()
            })
            .unwrap()
            .clone();
        unwritten.id = design::sketch_id("Unwritten");
        unwritten.owner = design::feature_id("Unwritten");
        line.id = design::entity_id("Unwritten");
        line.sketch = unwritten.id.clone();
        let unwritten_line = on(PickTarget::SketchEntity(line.id.clone()));
        ir.design.sketches.push(unwritten);
        ir.design.sketch_entities.push(line);

        rev.axis = Some(Construction::new(Vec::new(), Some(along_y(0.0))));
        let free = lower(&ir, &lineage, &rev).unwrap();
        assert!(axis_reports(&lineage).is_empty());
        let turned = ConstructionInput {
            reversed: Some(true),
            ..edge()
        };
        let planes = [PrincipalEntity::XyPlane, PrincipalEntity::YzPlane].map(principal);
        let unread = ConstructionInput {
            reference: Some(InputReference::Picks(Selection::new(
                Anchor::Input,
                Picks::Unread,
            ))),
            ..ConstructionInput::new()
        };
        let datum = on(PickTarget::Datum {
            feature: design::feature_id("Axis"),
            part: None,
        });
        let cases = [
            ("a model edge", vec![edge()]),
            ("an unread input", vec![unread]),
            ("a datum axis", vec![datum]),
            ("a reversed model edge", vec![turned]),
            ("two planes", planes.to_vec()),
            ("a line of an unwritten sketch", vec![unwritten_line]),
            (
                "a missing sketch entity",
                vec![on(PickTarget::SketchEntity(design::entity_id("Missing")))],
            ),
        ];
        for (case, inputs) in cases {
            for after in [Vec::new(), vec![PostStep::Flip(Dimension::Literal(true))]] {
                let axis: Construction<kinds::Axis> = Construction {
                    after,
                    ..Construction::new(inputs.clone(), Some(along_y(0.0)))
                };
                lineage.losses.borrow_mut().clear();
                rev.axis = Some(axis.clone());
                let written = lower(&ir, &lineage, &rev).unwrap();
                assert_eq!(
                    written["axis"],
                    json!({"type": "line", "origin": [0.0, 7.0, 0.0], "dir": [0.0, 1.0, 0.0]}),
                    "{case}"
                );
                assert_eq!(written["angle"], free["angle"], "{case}");
                let reports = axis_reports(&lineage);
                assert_eq!(reports.len(), 1, "{case}");
                assert!(reports[0].contains(design::feature_id("Rev1").as_str()));

                lineage.losses.borrow_mut().clear();
                let other = ConfigurationId::mint("synthetic:test:configuration#other").unwrap();
                let mut configured = axis.clone();
                configured.resolved_in.insert(other, along_y(1.0));
                let unresolved = Construction {
                    resolved: None,
                    ..axis
                };
                for refused in [unresolved, configured] {
                    rev.axis = Some(refused);
                    let written = lower(&ir, &lineage, &rev);
                    assert!(
                        matches!(written, Err(CodecError::NotImplemented(_))),
                        "{case}: {written:?}"
                    );
                }
                assert!(axis_reports(&lineage).is_empty(), "{case}");
            }
        }
    }

    #[test]
    fn an_axis_input_with_a_form_is_written_by_its_link() {
        let (_, ir, lineage, mut rev) = lowered_revolve();
        let sketch = ir.design.sketches[0].id.clone();
        let left = ir
            .design
            .sketch_entities
            .iter()
            .find(|entity| {
                let geometry = entity.definition.solved_curve();
                geometry
                    .and_then(super::super::sketch::line_points)
                    .is_some_and(|ends| ends.iter().all(|end| end[0] == 2.0))
            })
            .unwrap();
        let frame_axis = PickTarget::SketchFrame {
            sketch,
            entity: PrincipalEntity::YAxis,
        };
        for (kind, input, x) in [
            (
                "sketch_line",
                on(PickTarget::SketchEntity(left.id.clone())),
                2.0,
            ),
            ("sketch_axis", on(frame_axis), 0.0),
            ("world", principal(PrincipalEntity::YAxis), 0.0),
        ] {
            rev.axis = Some(Construction::new(vec![input], Some(along_y(x))));
            let written = lower(&ir, &lineage, &rev).unwrap();
            assert_eq!(written["axis"]["type"], kind);
            assert!(axis_reports(&lineage).is_empty(), "{kind}");
        }
    }

    #[test]
    fn free_line_axis_round_trips() {
        let (doc, ir, lineage, rev) = lowered_revolve();
        let written = lower(&ir, &lineage, &rev).unwrap();
        assert_eq!(written["axis"]["type"], "line");
        let mut round_trip_doc = doc.clone();
        round_trip_doc["features"][1] = written;
        let round_trip = crate::test_support::design_ir(&round_trip_doc);
        assert!(
            matches!(
                round_trip.design.features[1].definition.operation,
                FeatureOperation::Revolve(_)
            ),
            "free line axis decoded as {:?}",
            round_trip.design.features[1].definition.operation
        );
    }

    #[test]
    fn an_angle_that_the_reader_refuses_is_not_written() {
        let (_, ir, lineage, rev) = lowered_revolve();
        let turn = |degrees: f64| {
            Limit::Amount(Dimension::Literal(
                Angle::new(degrees.to_radians()).unwrap(),
            ))
        };
        for span in [
            Span::between(turn(-10.0), turn(90.0)),
            Span::between(turn(90.0), turn(0.0)),
            Span::between(turn(90.0), turn(400.0)),
            Span::one_side(turn(0.0)),
            Span::one_side(turn(400.0)),
        ] {
            let mut rev = rev.clone();
            rev.span = Some(span);
            let written = lower(&ir, &lineage, &rev);
            assert!(
                matches!(written, Err(CodecError::NotImplemented(_))),
                "{:?}: {written:?}",
                rev.span
            );
        }
    }

    #[test]
    fn every_level_refuses_one_region_of_a_sketch() {
        use cadmpeg_ir::design::ops::sketch::PlanarCurve;
        let (_, mut ir, lineage, mut rev) = lowered_revolve();
        let sketch = ir.design.sketches[0].id.clone();
        let edges = ir
            .design
            .sketch_entities
            .iter()
            .filter(|entity| entity.sketch == sketch)
            .filter(|entity| {
                entity.construction != Some(true)
                    && !matches!(
                        entity.definition.solved_curve(),
                        Some(PlanarCurve::Point(_))
                    )
            })
            .map(|entity| BoundaryUse::whole(entity.id.clone()))
            .collect();
        ir.design.sketches[0].loops.clear();
        rev.loops = Some(LoopNesting::EveryLevel);
        rev.profile = cadmpeg_test_support::design::picked(PickTarget::SketchRegion {
            sketch,
            region: SketchRegion {
                outer: edges,
                ..SketchRegion::new()
            },
        });
        let written = lower(&ir, &lineage, &rev);
        assert!(
            matches!(&written, Err(CodecError::NotImplemented(reason)) if reason.contains("loop nesting")),
            "{written:?}"
        );
    }
}
