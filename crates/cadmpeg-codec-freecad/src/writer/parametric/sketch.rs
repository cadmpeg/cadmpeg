// SPDX-License-Identifier: Apache-2.0

pub(super) mod boundary;
mod constraints;

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::CodecError;
use cadmpeg_ir::design::construction::{
    ConstructionInput, InputReference, PostStep, Relation, ScalarDimension, Subject,
};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ids::ContainerId;
use cadmpeg_ir::design::ops::sketch::{
    DefiningRole, EntityDefinition, Planar, PlanarCurve, Sketch, SketchConstraint, SketchEntity,
    SketchPlane, SolveState,
};
use cadmpeg_ir::design::selection::{Anchor, Picks, PrincipalEntity};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{FinitePoint2, UnitVector2, UnitVector3};
use cadmpeg_ir::transform::Transform;

use self::constraints::{Constraint, Selector};
use super::parameters::Parameters;
use super::{expressions, local_settings, unsupported};
use crate::builder::{FcstdDocumentBuilder, FcstdPropertyValue};
use crate::loss::FreecadLossCode;
use crate::writer::synthesis::{dropped, placement, value};

#[derive(Clone, Debug)]
enum Curve {
    Line {
        start: FinitePoint2,
        end: FinitePoint2,
        construction: bool,
    },
    Circle {
        center: FinitePoint2,
        radius: f64,
        construction: bool,
    },
    /// An arc that runs counterclockwise.
    Arc {
        center: FinitePoint2,
        radius: f64,
        start: f64,
        end: f64,
        construction: bool,
    },
    Point {
        point: FinitePoint2,
        construction: bool,
    },
}

#[derive(Debug)]
pub(super) struct SketchPlan {
    placement: Transform,
    offset: Transform,
    geometry: Vec<Curve>,
    constraints: Vec<Constraint>,
    pub(super) loops: boundary::Loops,
}

const INFINITE_LINE_REACH_MM: f64 = 50.0;

/// The end of an arc from `start` to `end` as an angle after `start`.
fn counterclockwise_end(start: f64, end: f64) -> f64 {
    if end > start {
        end
    } else {
        start + (end - start).rem_euclid(std::f64::consts::TAU)
    }
}

fn segment_of(through: FinitePoint2, direction: UnitVector2) -> Option<[FinitePoint2; 2]> {
    let (at, [du, dv]) = (through.get(), direction.get());
    let end = |reach: f64| {
        FinitePoint2::new(Point2 {
            u: at.u + reach * du,
            v: at.v + reach * dv,
        })
    };
    Some([end(-INFINITE_LINE_REACH_MM)?, end(INFINITE_LINE_REACH_MM)?])
}

fn refuse(reason: impl Into<String>) -> CodecError {
    unsupported(format!("sketch: {}", reason.into()))
}

fn xy_support(input: &ConstructionInput, owner: Option<&ContainerId>) -> bool {
    let Some(role) = &input.role else {
        return false;
    };
    let placed = match (&role.relation, &input.value) {
        (Relation::Coincident, None)
        | (Relation::Offset, Some(ScalarDimension::Length(Dimension::Literal(_)))) => {
            role.subject == Subject::Whole && input.reversed != Some(true)
        }
        _ => false,
    };
    placed
        && matches!(
            input.principal(),
            Some((PrincipalEntity::XyPlane, container))
                if container.is_none() || container == owner
        )
}

fn literal_step(step: &PostStep) -> bool {
    match step {
        PostStep::Fixed(frame) => frame.is_proper_rigid(),
        PostStep::Flip(value) => matches!(value, Dimension::Literal(_)),
        PostStep::Translate { distance, .. } => matches!(distance, Dimension::Literal(_)),
        PostStep::Rotate { angle, .. } => matches!(angle, Dimension::Literal(_)),
        PostStep::AxisRotate { axis, angle } => {
            matches!(angle, Dimension::Literal(_))
                && axis.iter().all(|x| matches!(x, Dimension::Literal(_)))
        }
    }
}

fn sketch_frame(
    ir: &CadIr,
    sketch: &Sketch,
    owner: Option<&ContainerId>,
    losses: &mut Vec<LossNote>,
) -> Result<Transform, CodecError> {
    if !sketch.native_options.is_empty() || local_settings(&sketch.source_settings).next().is_some()
    {
        return Err(refuse("sketch has unsupported native options"));
    }
    let SketchPlane::Placed(plane) = &sketch.plane else {
        return Err(refuse("block sketch is unsupported"));
    };
    if !plane.after.iter().all(literal_step)
        || plane.solution.is_some()
        || !plane.resolved_in.is_empty()
    {
        return Err(refuse(
            "plane has a nonliteral post-step, selected solution, or configuration placement",
        ));
    }
    if plane.mode.as_ref().is_some_and(|mode| {
        !mode.native_options.is_empty() || local_settings(&mode.source_settings).next().is_some()
    }) {
        return Err(refuse("plane has unsupported mode settings"));
    }
    let frame = plane
        .resolved
        .as_ref()
        .ok_or_else(|| refuse("plane has no resolved frame"))?;
    if !frame.is_orthonormal(&ir.tolerances) {
        return Err(refuse("plane frame is not orthonormal"));
    }
    let desired = frame.to_transform();
    if !desired.is_proper_rigid() {
        return Err(refuse("placement is not a proper rigid frame"));
    }
    if matches!(
        sketch.solve.state,
        Some(SolveState::Over | SolveState::Inconsistent | SolveState::Native(_))
    ) || sketch.solve.status == cadmpeg_ir::design::evaluation::EvaluationStatus::Failed
    {
        return Err(refuse("sketch solver state is unresolved or inconsistent"));
    }
    match plane.inputs.as_slice() {
        [] => (),
        [input] if xy_support(input, owner) => (),
        [ConstructionInput {
            role: None,
            reference: Some(InputReference::Picks(selection)),
            value: None,
            reversed: None,
        }] if ir.design.sketches.len() == 1
            && desired == Transform::identity()
            && plane.mode.is_none()
            && plane.after.is_empty()
            && selection.at == Anchor::Input
            && selection.native.is_none()
            && matches!(selection.picks, Picks::Unread) =>
        {
            losses.push(FreecadLossCode::WriterPlaneAssumed.note(format!(
                    "FCStd export assumes the origin XY plane for sketch {} with unread support and an identity frame",
                    sketch.id
                )));
        }
        _ => return Err(refuse("support must resolve to the XY plane")),
    }
    if plane.mode.is_some()
        || !plane.after.is_empty()
        || plane.inputs.iter().any(|input| input.role.is_some())
    {
        dropped(
            losses,
            sketch.id.as_str(),
            "source plane construction details replaced by XY attachment and a fixed offset",
        );
    }
    if sketch.native_ref.is_some()
        || sketch.solve.state.is_some()
        || sketch.solve.status != cadmpeg_ir::design::evaluation::EvaluationStatus::Current
    {
        dropped(
            losses,
            sketch.id.as_str(),
            "source solver metadata or native reference",
        );
    }
    Ok(desired)
}

#[derive(Default)]
pub(super) struct Members<'a> {
    pub(super) entities: Vec<&'a SketchEntity<Planar>>,
    pub(super) constraints: Vec<&'a SketchConstraint<Planar>>,
}

pub(super) fn lower(
    ir: &CadIr,
    sketch: &Sketch,
    members: Members<'_>,
    parameters: &Parameters,
    owner: Option<&ContainerId>,
    losses: &mut Vec<LossNote>,
) -> Result<SketchPlan, CodecError> {
    let placement = sketch_frame(ir, sketch, owner, losses)?;
    let offset = super::xy_plane()
        .try_inverse_affine()
        .and_then(|inverse| inverse.compose(placement))
        .map_err(|_| refuse("invalid local attachment offset"))?;
    let mut geometry = Vec::new();
    let mut selectors = BTreeMap::new();
    let mut curves = BTreeSet::new();
    let mut role_points = Vec::new();
    for entity in members.entities {
        let id = &entity.id;
        let EntityDefinition::Free(curve) = &entity.definition else {
            return Err(refuse(format!("Defined sketch entity {id}")));
        };
        if !entity.native_options.is_empty()
            || local_settings(&entity.source_settings).next().is_some()
            || entity.centerline == Some(true)
        {
            return Err(refuse(format!(
                "unsupported options or centerline on entity {id}"
            )));
        }
        if entity.native_ref.is_some() || entity.native.is_some() {
            dropped(losses, id.as_str(), "sketch entity native identity");
        }
        if !entity.roles.is_empty() {
            if !matches!(curve, PlanarCurve::Point(_)) {
                return Err(refuse(format!("unsupported non-point role on entity {id}")));
            }
            dropped(
                losses,
                id.as_str(),
                "independent point record replaced by curve point selectors",
            );
            role_points.push(entity);
            continue;
        }
        let segment = match curve {
            PlanarCurve::InfiniteLine { through, direction } => segment_of(*through, *direction)
                .filter(|[start, end]| start != end)
                .map(|[start, end]| PlanarCurve::Line { start, end }),
            _ => None,
        };
        if segment.is_some() {
            losses.push(FreecadLossCode::WriterLineLengthAssumed.note(format!(
                "FCStd export writes the infinite sketch line {id} as a construction line; the source states no length for it"
            )));
        }
        let construction = entity.construction == Some(true) || segment.is_some();
        let item = match segment.as_ref().unwrap_or(curve) {
            PlanarCurve::Line { start, end } if start != end => Curve::Line {
                start: *start,
                end: *end,
                construction,
            },
            PlanarCurve::Circle { center, radius } => Curve::Circle {
                center: *center,
                radius: radius.get(),
                construction,
            },
            PlanarCurve::Arc {
                center,
                radius,
                start,
                end,
            } if start != end => Curve::Arc {
                center: *center,
                radius: radius.get(),
                start: start.get(),
                end: counterclockwise_end(start.get(), end.get()),
                construction,
            },
            PlanarCurve::Point(point) if construction => Curve::Point {
                point: *point,
                construction,
            },
            _ => {
                return Err(refuse(format!(
                    "unsupported or degenerate curve on entity {id}"
                )))
            }
        };
        if !construction {
            curves.insert(id);
        }
        selectors.insert(
            id,
            Selector::new(
                geometry.len(),
                i32::from(matches!(item, Curve::Point { .. })),
            )?,
        );
        geometry.push(item);
    }
    check_region(region, &curves)?;
    let loops = boundary::loops(&geometry, ir.tolerances.linear.get())?;
    if !sketch.loops.is_empty() {
        dropped(
            losses,
            sketch.id.as_str(),
            "sketch loop inventory replaced by the profile of all curves",
        );
    }
    let mut joins = Vec::new();
    let linear = ir.tolerances.linear.get();
    for point in role_points {
        let EntityDefinition::Free(PlanarCurve::Point(position_value)) = &point.definition else {
            continue;
        };
        let point_at = position_value.get();
        let mut selected = BTreeSet::new();
        for role in &point.roles {
            let target = selectors
                .get(&role.of)
                .ok_or_else(|| refuse(format!("unresolved role target {}", role.of)))?;
            let (position, expected) = match (target.curve(&geometry), &role.role) {
                (Some(Curve::Line { start, .. }), DefiningRole::Start) => (1, start.get()),
                (Some(Curve::Line { end, .. }), DefiningRole::End) => (2, end.get()),
                (
                    Some(Curve::Arc {
                        center,
                        radius,
                        start,
                        ..
                    }),
                    DefiningRole::Start,
                ) => (1, boundary::on_circle(center.get(), *radius, *start)),
                (
                    Some(Curve::Arc {
                        center,
                        radius,
                        end,
                        ..
                    }),
                    DefiningRole::End,
                ) => (2, boundary::on_circle(center.get(), *radius, *end)),
                (
                    Some(Curve::Circle { center, .. } | Curve::Arc { center, .. }),
                    DefiningRole::Center,
                ) => (3, center.get()),
                _ => return Err(refuse(format!("invalid point role on {}", point.id))),
            };
            if (point_at.u - expected.u).hypot(point_at.v - expected.v) > linear {
                losses.push(crate::loss::FreecadLossCode::WriterRecordOmitted.note(format!(
                    "FCStd export moves {} onto its curve endpoint: defining role position differs from its curve endpoint",
                    point.id
                )));
            }
            selected.insert(Selector {
                position,
                ..*target
            });
        }
        let first = selected
            .pop_first()
            .ok_or_else(|| refuse("empty point role"))?;
        selectors.insert(&point.id, first);
        joins.extend(
            selected
                .into_iter()
                .map(|other| Constraint::coincident(first, other)),
        );
    }
    let mut lowered_constraints = Vec::new();
    for record in members.constraints {
        match constraints::lower(record, parameters, &selectors, &geometry) {
            Ok(constraint) => {
                if record.native_ref.is_some() {
                    dropped(losses, record.id.as_str(), "constraint native reference");
                }
                lowered_constraints.push(constraint);
            }
            Err(CodecError::NotImplemented(reason)) => {
                dropped(losses, record.id.as_str(), &reason);
            }
            Err(error) => return Err(error),
        }
    }
    lowered_constraints.extend(joins);
    Ok(SketchPlan {
        placement,
        offset,
        geometry,
        constraints: lowered_constraints,
        loops,
    })
}

impl SketchPlan {
    pub(super) fn emit(
        &self,
        builder: &mut FcstdDocumentBuilder,
        name: &str,
        xy: &str,
    ) -> Result<(), CodecError> {
        builder
            .add_object(name, "Sketcher::SketchObject")?
            .add_dependency(name, xy)?
            .add_property(
                name,
                "AttachmentSupport",
                "App::PropertyLinkSubList",
                vec![value(
                    "LinkSubList",
                    &[("count", "1".into())],
                    vec![value(
                        "Link",
                        &[("obj", xy.to_owned()), ("sub", String::new())],
                        vec![],
                    )],
                )],
            )?
            .add_property(
                name,
                "MapMode",
                "App::PropertyEnumeration",
                vec![FcstdPropertyValue::attribute("Integer", "value", "5")],
            )?;
        placement(builder, name, "AttachmentOffset", self.offset)?;
        placement(builder, name, "Placement", self.placement)?;
        let geometry = self
            .geometry
            .iter()
            .enumerate()
            .map(|(index, curve)| {
                let id = (index + 1).to_string();
                let (type_name, carrier, construction) = match curve {
                    Curve::Line {
                        start,
                        end,
                        construction,
                    } => {
                        let start = start.get();
                        let end = end.get();
                        (
                            "Part::GeomLineSegment",
                            value(
                                "LineSegment",
                                &[
                                    ("StartX", start.u.to_string()),
                                    ("StartY", start.v.to_string()),
                                    ("StartZ", "0".into()),
                                    ("EndX", end.u.to_string()),
                                    ("EndY", end.v.to_string()),
                                    ("EndZ", "0".into()),
                                ],
                                vec![],
                            ),
                            *construction,
                        )
                    }
                    Curve::Circle {
                        center,
                        radius,
                        construction,
                    } => {
                        let center = center.get();
                        (
                            "Part::GeomCircle",
                            value(
                                "Circle",
                                &[
                                    ("CenterX", center.u.to_string()),
                                    ("CenterY", center.v.to_string()),
                                    ("CenterZ", "0".into()),
                                    ("NormalX", "0".into()),
                                    ("NormalY", "0".into()),
                                    ("NormalZ", "1".into()),
                                    ("AngleXU", "0".into()),
                                    ("Radius", radius.to_string()),
                                ],
                                vec![],
                            ),
                            *construction,
                        )
                    }
                    Curve::Arc {
                        center,
                        radius,
                        start,
                        end,
                        construction,
                    } => {
                        let center = center.get();
                        (
                            "Part::GeomArcOfCircle",
                            value(
                                "ArcOfCircle",
                                &[
                                    ("CenterX", center.u.to_string()),
                                    ("CenterY", center.v.to_string()),
                                    ("CenterZ", "0".into()),
                                    ("NormalX", "0".into()),
                                    ("NormalY", "0".into()),
                                    ("NormalZ", "1".into()),
                                    ("AngleXU", "0".into()),
                                    ("Radius", radius.to_string()),
                                    ("StartAngle", start.to_string()),
                                    ("EndAngle", end.to_string()),
                                ],
                                vec![],
                            ),
                            *construction,
                        )
                    }
                    Curve::Point {
                        point,
                        construction,
                    } => {
                        let point = point.get();
                        (
                            "Part::GeomPoint",
                            value(
                                "GeomPoint",
                                &[
                                    ("X", point.u.to_string()),
                                    ("Y", point.v.to_string()),
                                    ("Z", "0".into()),
                                ],
                                vec![],
                            ),
                            *construction,
                        )
                    }
                };
                let mode = if construction {
                    "00000000000000000000000000000010"
                } else {
                    "00000000000000000000000000000000"
                };
                value(
                    "Geometry",
                    &[
                        ("type", type_name.into()),
                        ("id", id.clone()),
                        ("migrated", "1".into()),
                    ],
                    vec![
                        value(
                            "GeoExtensions",
                            &[("count", "1".into())],
                            vec![value(
                                "GeoExtension",
                                &[
                                    ("type", "Sketcher::SketchGeometryExtension".into()),
                                    ("id", id),
                                    ("internalGeometryType", "0".into()),
                                    ("geometryModeFlags", mode.into()),
                                    ("geometryLayer", "0".into()),
                                ],
                                vec![],
                            )],
                        ),
                        carrier,
                        FcstdPropertyValue::attribute(
                            "Construction",
                            "value",
                            if construction { "1" } else { "0" },
                        ),
                    ],
                )
            })
            .collect::<Vec<_>>();
        builder.add_property(
            name,
            "Geometry",
            "Part::PropertyGeometryList",
            vec![value(
                "GeometryList",
                &[("count", geometry.len().to_string())],
                geometry,
            )],
        )?;
        let constraints = self
            .constraints
            .iter()
            .map(Constraint::xml)
            .collect::<Vec<_>>();
        builder.add_property(
            name,
            "Constraints",
            "Sketcher::PropertyConstraintList",
            vec![value(
                "ConstraintList",
                &[("count", constraints.len().to_string())],
                constraints,
            )],
        )?;
        let bindings = self
            .constraints
            .iter()
            .enumerate()
            .filter_map(|(index, constraint)| {
                constraint
                    .expression()
                    .map(|expression| (format!("Constraints[{index}]"), expression.clone()))
            })
            .collect::<Vec<_>>();
        expressions(builder, name, &bindings)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_ir::design::ops::sketch::DefiningRole;
    use cadmpeg_ir::scalar::UnitVector3;
    use cadmpeg_test_support::design;

    #[test]
    fn drifted_defining_role_keeps_join_and_reports_move() {
        let mut ir = design::cube();
        let frame = design::frame(UnitVector3::Z_AXIS);
        design::push_sketch(
            &mut ir,
            "Drifted",
            frame,
            vec![
                design::line([0.0, 0.0], [10.0, 0.0]),
                design::line([10.0, 0.0], [10.0, 10.0]),
                design::line([10.0, 10.0], [0.0, 10.0]),
                design::line([0.0, 10.0], [0.0, 0.0]),
            ],
        );
        // Point lies 1.0 mm away from line 0 start (0, 0) and line 3 end (0, 0).
        design::push_defining_point(
            &mut ir,
            "Drifted",
            "corner",
            [1.0, 0.0],
            &[
                ("Drifted-0", DefiningRole::Start),
                ("Drifted-3", DefiningRole::End),
            ],
        );
        let sketch = &ir.design.sketches[0];
        let entities: Vec<_> = ir
            .design
            .sketch_entities
            .iter()
            .filter(|entity| entity.sketch == sketch.id)
            .collect();
        let members = Members {
            entities,
            constraints: Vec::new(),
        };
        let parameters =
            Parameters::lower(&[], &ir.design.scopes[0].definition, &mut Vec::new()).unwrap();
        let mut losses = Vec::new();
        let plan = lower(&ir, sketch, members, &parameters, None, &mut losses)
            .expect("drifted defining role keeps sketch valid");
        assert_eq!(
            plan.constraints.len(),
            1,
            "expected coincident join constraint to remain"
        );
        assert!(
            losses.iter().any(|loss| {
                loss.message.contains("FCStd export moves")
                    && loss.message.contains("synthetic:test:sketch-entity#corner")
                    && !loss.message.contains("omits")
            }),
            "expected move loss note without 'omits', got {losses:#?}"
        );
    }
}
