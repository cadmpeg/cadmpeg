// SPDX-License-Identifier: Apache-2.0
//! Revolve projection and revolve axis binding.

use crate::design::feature_project::unique_feature_match;
use crate::design::geometry::line_or_arc_point;
use crate::design::sketch_curves::CurveName;
use crate::design::sketches::SketchGeometry;
use cadmpeg_f3d_native::ids;
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::sketch_geometry::SketchCurveGeometry;
use cadmpeg_f3d_native::records::sketch_geometry::SketchCurveIdentity;
use cadmpeg_f3d_native::records::sketch_placement::DesignSketchPlacement;
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup;
use cadmpeg_f3d_native::records::topology::edge_identity::DesignEdgeOperand;
use cadmpeg_ir::design::construction::{AxisValue, FrameValue};
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::design::regions::linear_form::{LinearForm, Side};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::Angle;

pub(crate) struct AxisSources<'a> {
    pub(crate) edges: &'a [DesignEdgeOperand],
    pub(crate) entities:
        &'a [cadmpeg_f3d_native::records::topology::entity_selection::DesignEntitySelectionOperand],
    pub(crate) placements: &'a [DesignSketchPlacement],
    pub(crate) curves: &'a [SketchCurveIdentity],
    pub(crate) foot_origin: &'a std::collections::BTreeSet<String>,
    pub(crate) types: &'a [cadmpeg_f3d_native::records::entity_header::SegmentType],
}

fn scope_edges<'a>(
    scope: &DesignParameterScope,
    member: u32,
    edges: &'a [DesignEdgeOperand],
) -> impl Iterator<Item = &'a DesignEdgeOperand> {
    let (id, record_index) = (scope.id.clone(), scope.record_index);
    edges.iter().filter(move |operand| {
        native_stream(&operand.id) == native_stream(&id)
            && operand.scope_record_index == record_index
            && operand.record_index() == member
    })
}

pub(crate) fn record_axis(
    scope: &DesignParameterScope,
    group: &DesignConstructionOperandGroup,
    member: u32,
    sources: &AxisSources<'_>,
) -> Option<(AxisValue, String)> {
    let mut edges = scope_edges(scope, member, sources.edges);
    match (edges.next(), edges.next()) {
        (Some(edge), None) => edge.resolved_axis.map(|axis| {
            let axis = AxisValue {
                origin: axis.origin,
                direction: axis.direction,
            };
            (axis, edge.id.clone())
        }),
        (Some(_), Some(_)) => None,
        (None, _) => resolve_sketch_axis_selection(
            scope,
            group,
            member,
            sources.entities,
            sources.placements,
            sources.curves,
            sources.foot_origin,
        )
        .or_else(|| {
            design_geometry_axis_selection(
                scope,
                group,
                member,
                sources.entities,
                sources.placements,
                sources.types,
            )
        }),
    }
}

pub(super) fn revolve_face_axis_operand<'a>(
    scope: &DesignParameterScope,
    axis_group: &DesignConstructionOperandGroup,
    axis_member: u32,
    face_operands: &'a [cadmpeg_f3d_native::records::topology::face::DesignFaceOperand],
) -> Option<&'a cadmpeg_f3d_native::records::topology::face::DesignFaceOperand> {
    let stream = native_stream(&scope.id);
    let operand = unique_feature_match(face_operands.iter().filter(|operand| {
        native_stream(&operand.id) == stream
            && operand.scope_record_index == scope.record_index
            && operand.group_record_index() == Some(axis_group.record_index)
            && operand.group_member_ordinal() == Some(0)
            && operand.record_index() == axis_member
    }))?;
    (crate::design::face_resolve::historical_face_operand_candidate_iter(operand)
        .next()
        .is_some())
    .then_some(operand)
}

type ProfilePart<'a> = (
    &'a cadmpeg_ir::design::ids::SketchEntityId,
    Option<[f64; 2]>,
);

fn selected_revolve_profile_parts<'a>(
    profile: &'a crate::design::profiles::PlanarProfileRef,
    sketch: &'a crate::design::sketches::Sketch,
) -> Option<Vec<ProfilePart<'a>>> {
    use crate::design::profiles::{PlanarProfileRef, SketchProfileRegion};
    let mut entities = Vec::new();
    let mut add_loop = |index: u32| {
        let loop_ = sketch.profiles.get(usize::try_from(index).ok()?)?;
        entities.extend(loop_.iter().map(|use_| (&use_.entity, None)));
        Some(())
    };
    match profile {
        PlanarProfileRef::Sketch(_) => {
            entities.extend(
                sketch
                    .profiles
                    .iter()
                    .flatten()
                    .map(|use_| (&use_.entity, None)),
            );
        }
        PlanarProfileRef::SketchProfiles { profiles, .. } => {
            for index in profiles {
                add_loop(*index)?;
            }
        }
        PlanarProfileRef::SketchRegions { regions, .. } => {
            for region in regions {
                if let SketchProfileRegion::Loops { loops } = region {
                    for index in loops.indices() {
                        add_loop(index)?;
                    }
                }
            }
            for region in regions {
                entities.extend(
                    region
                        .trimmed_uses()
                        .map(|use_| (&use_.entity, Some(use_.parameter_range.endpoints()))),
                );
            }
        }
        PlanarProfileRef::SketchEntities {
            entities: selected, ..
        } => {
            entities.extend(selected.iter().map(|entity| (entity, None)));
        }
        _ => return None,
    }
    Some(entities)
}

/// Whether an axis runs against the direction in which a right-handed turn
/// carries the selected profile toward the sketch normal, or toward its
/// reverse when `reversed`. `None` when the axis is not parallel to the sketch
/// plane or the profile does not lie on one side of the axis.
pub(crate) fn runs_against(
    axis_origin: Point3,
    direction: Vector3,
    sketch: &crate::design::sketches::Sketch,
    profile: &crate::design::profiles::PlanarProfileRef,
    sketch_entities: &[crate::design::sketches::SketchEntity],
    reversed: bool,
    (linear_tolerance, angular_tolerance): (f64, f64),
) -> Option<bool> {
    let form = toward_normal((axis_origin, direction), sketch, angular_tolerance)?;
    let mut side = Side::On;
    for (entity_id, piece) in selected_revolve_profile_parts(profile, sketch)? {
        let entity = sketch_entities
            .iter()
            .find(|entity| entity.id() == entity_id)?;
        side = side.and(curve_side(form, &entity.geometry, piece, linear_tolerance)?);
    }
    turns_against(side, reversed)
}

/// The rate at which a right-handed turn about `axis` moves a point of
/// `sketch` along its normal. `None` when the axis is not parallel to the
/// sketch plane.
fn toward_normal(
    (origin, direction): (Point3, Vector3),
    sketch: &crate::design::sketches::Sketch,
    angular_tolerance: f64,
) -> Option<LinearForm> {
    let frame = sketch.frame;
    let frame = FrameValue::from_normal_and_u_axis(frame.origin, frame.normal, frame.u_axis)?;
    LinearForm::toward_normal_in_plane(&frame, origin, direction, angular_tolerance, None)
}

fn curve_side(
    form: LinearForm,
    geometry: &SketchGeometry,
    piece: Option<[f64; 2]>,
    tolerance: f64,
) -> Option<Side> {
    let curve = geometry.curve()?;
    match (curve, piece) {
        (PlanarCurve::Line { .. }, Some(ends)) => {
            let [start, end] = ends.map(|parameter| line_or_arc_point(curve, parameter));
            Some(Side::of(form.hull([start?, end?])?, tolerance))
        }
        (
            PlanarCurve::Circle { center, radius } | PlanarCurve::Arc { center, radius, .. },
            Some([start, end]),
        ) => {
            let part = PlanarCurve::Arc {
                center: *center,
                radius: *radius,
                start: Angle::new(start.min(end))?,
                end: Angle::new(start.max(end))?,
            };
            form.side(&part, tolerance)
        }
        (
            PlanarCurve::Ellipse {
                center,
                major,
                radii,
                ..
            },
            Some([start, end]),
        ) => {
            let part = PlanarCurve::Ellipse {
                center: *center,
                major: *major,
                radii: *radii,
                range: Some([Angle::new(start.min(end))?, Angle::new(start.max(end))?]),
            };
            form.side(&part, tolerance)
        }
        _ => form.side(curve, tolerance),
    }
}

fn turns_against(side: Side, reversed: bool) -> Option<bool> {
    match side {
        Side::Positive => Some(reversed),
        Side::Negative => Some(!reversed),
        Side::On | Side::Both => None,
    }
}

pub(crate) fn leans_against<'a>(
    axis: (Point3, Vector3),
    sketch: &crate::design::sketches::Sketch,
    curves: impl IntoIterator<Item = &'a crate::design::sketches::SketchEntity>,
    reversed: bool,
    (linear_tolerance, angular_tolerance): (f64, f64),
) -> Option<bool> {
    let form = toward_normal(axis, sketch, angular_tolerance)?;
    let (mut against, mut along) = (0_usize, 0_usize);
    for curve in curves {
        let side = curve_side(form, &curve.geometry, None, linear_tolerance);
        match side.and_then(|side| turns_against(side, reversed)) {
            Some(true) => against += 1,
            Some(false) => along += 1,
            None => {}
        }
    }
    (against != along).then_some(against > along)
}

/// Whether an axis runs against the direction in which a right-handed turn
/// carries a profile toward `normal`, or toward its reverse when `reversed`.
/// The profile lies in a plane of that normal and its points `points` lie on
/// the profile. `None` when the axis is not parallel to the plane or the
/// profile does not lie on one side of the axis.
pub(crate) fn runs_against_plane(
    (axis_origin, direction): (Point3, Vector3),
    normal: Vector3,
    points: impl IntoIterator<Item = Point3>,
    reversed: bool,
    (linear_tolerance, angular_tolerance): (f64, f64),
) -> Option<bool> {
    let normal = normal.unit()?;
    let direction = direction.unit()?;
    if direction.dot(normal).abs() > angular_tolerance {
        return None;
    }
    let across = normal.cross(direction);
    let side = points
        .into_iter()
        .map(|point| point.vector_from(axis_origin).dot(across))
        .map(|offset| Side::of([offset; 2], linear_tolerance))
        .fold(Side::On, Side::and);
    turns_against(side, reversed)
}

pub(crate) fn face_axis(
    scope: &DesignParameterScope,
    group: &DesignConstructionOperandGroup,
    member: u32,
    entity_selection_operands: &[cadmpeg_f3d_native::records::topology::entity_selection::DesignEntitySelectionOperand],
    face_operands: &[cadmpeg_f3d_native::records::topology::face::DesignFaceOperand],
    (faces, surfaces): (
        &[cadmpeg_ir::topology::Face],
        &[cadmpeg_ir::geometry::Surface],
    ),
    design_types: &[cadmpeg_f3d_native::records::entity_header::SegmentType],
) -> Option<AxisValue> {
    let stream = native_stream(&scope.id)?;
    let selection = unique_feature_match(entity_selection_operands.iter().filter(|operand| {
        native_stream(&operand.id) == Some(stream)
            && operand.scope_record_index == scope.record_index
            && operand.group_record_index == group.record_index
            && operand.group_member_ordinal == 0
            && operand.record_index() == member
    }));
    let entity_face_slot = match selection {
        Some(selection)
            if crate::design::decode::meta::classify_origin_entity(
                design_types,
                stream,
                selection.primary_identity,
            ) == crate::design::decode::meta::OriginClassification::NotOrigin =>
        {
            selection
                .historical_face_candidates
                .first()
                .map(|candidate| candidate.face_slot)
                .filter(|slot| {
                    selection
                        .historical_face_candidates
                        .iter()
                        .all(|candidate| candidate.face_slot == *slot)
                })
        }
        _ => None,
    };
    let entity_axis = entity_face_slot.and_then(|face_slot| {
        analytic_axis_for_face(&ids::brep_face_id(face_slot), faces, surfaces)
    });
    let recipe_axis =
        revolve_face_axis_operand(scope, group, member, face_operands).and_then(|operand| {
            let first_face =
                crate::design::face_resolve::historical_face_operand_candidate_iter(operand)
                    .min_by(|left, right| left.as_str().cmp(right.as_str()))?;
            let first = analytic_axis_for_face(first_face, faces, surfaces)?;
            crate::design::face_resolve::historical_face_operand_candidate_iter(operand)
                .map(|face_id| analytic_axis_for_face(face_id, faces, surfaces))
                .all(|axis| {
                    axis.is_some_and(|axis| {
                        cadmpeg_f3d_native::history_records::same_axis_line(
                            (first.origin.get(), first.direction),
                            (axis.origin.get(), axis.direction),
                        )
                    })
                })
                .then_some(first)
        });
    match (entity_axis, recipe_axis) {
        (Some(entity), Some(recipe))
            if cadmpeg_f3d_native::history_records::same_axis_line(
                (entity.origin.get(), entity.direction),
                (recipe.origin.get(), recipe.direction),
            ) =>
        {
            Some(entity)
        }
        (Some(axis), None) | (None, Some(axis)) => Some(axis),
        _ => None,
    }
}

pub(super) fn analytic_axis_for_face(
    face_id: &cadmpeg_ir::ids::FaceId,
    faces: &[cadmpeg_ir::topology::Face],
    surfaces: &[cadmpeg_ir::geometry::Surface],
) -> Option<AxisValue> {
    let face = unique_feature_match(faces.iter().filter(|face| &face.id == face_id))?;
    let surface =
        unique_feature_match(surfaces.iter().filter(|surface| surface.id == face.surface))?;
    analytic_surface_axis(&surface.geometry)
}

pub(super) fn analytic_surface_axis(
    geometry: &cadmpeg_ir::geometry::SurfaceGeometry,
) -> Option<AxisValue> {
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};

    let (origin, direction) = match geometry {
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane_surface)) => {
            (plane_surface.origin(), *plane_surface.frame().axis())
        }
        SurfaceGeometry::Solved(surface) => surface.revolution_axis()?,
        SurfaceGeometry::Procedural { .. } => return None,
    };
    Some(AxisValue { origin, direction })
}

pub(super) fn design_geometry_axis_selection(
    scope: &DesignParameterScope,
    axis_group: &DesignConstructionOperandGroup,
    axis_member: u32,
    entity_selection_operands: &[cadmpeg_f3d_native::records::topology::entity_selection::DesignEntitySelectionOperand],
    placements: &[DesignSketchPlacement],
    design_types: &[cadmpeg_f3d_native::records::entity_header::SegmentType],
) -> Option<(AxisValue, String)> {
    let stream = native_stream(&scope.id)?;
    let selection = unique_feature_match(entity_selection_operands.iter().filter(|operand| {
        native_stream(&operand.id) == Some(stream)
            && operand.scope_record_index == scope.record_index
            && operand.group_record_index == axis_group.record_index
            && operand.group_member_ordinal == 0
            && operand.record_index() == axis_member
    }))?;
    if placements.iter().any(|placement| {
        native_stream(&placement.id) == Some(stream)
            && placement.entity_id.suffix() == selection.primary_identity
    }) {
        return None;
    }
    let crate::design::decode::meta::OriginClassification::Origin(
        crate::design::decode::meta::OriginEntity::Axis(ordinal),
    ) = crate::design::decode::meta::classify_origin_entity(
        design_types,
        stream,
        selection.primary_identity,
    )
    else {
        return None;
    };
    let direction = match ordinal {
        0 => cadmpeg_ir::units::UnitVector3::X_AXIS,
        1 => cadmpeg_ir::units::UnitVector3::Y_AXIS,
        2 => cadmpeg_ir::units::UnitVector3::Z_AXIS,
        _ => return None,
    };
    let axis = AxisValue {
        origin: cadmpeg_ir::units::FinitePoint3::ZERO,
        direction,
    };
    Some((axis, selection.id.clone()))
}

pub(super) fn resolve_sketch_axis_selection(
    scope: &DesignParameterScope,
    axis_group: &DesignConstructionOperandGroup,
    axis_member: u32,
    entity_selection_operands: &[cadmpeg_f3d_native::records::topology::entity_selection::DesignEntitySelectionOperand],
    placements: &[DesignSketchPlacement],
    curve_identities: &[SketchCurveIdentity],
    foot_origin: &std::collections::BTreeSet<String>,
) -> Option<(AxisValue, String)> {
    let stream = native_stream(&scope.id)?;
    let selection = unique_feature_match(entity_selection_operands.iter().filter(|operand| {
        native_stream(&operand.id) == Some(stream)
            && operand.scope_record_index == scope.record_index
            && operand.group_record_index == axis_group.record_index
            && operand.group_member_ordinal == 0
            && operand.record_index() == axis_member
    }))?;
    let placement =
        DesignSketchPlacement::sole_of_suffix(placements, stream, selection.primary_identity)?;
    let curve = CurveName::of_selection(stream, selection)?.sole_of(curve_identities)?;
    let SketchCurveGeometry::Line {
        start, direction, ..
    } = curve.geometry.as_ref()?
    else {
        return None;
    };
    let axis = sketch_line_axis(
        placement,
        foot_origin.contains(&placement.id),
        start.as_raw(),
        direction.as_raw(),
    )?;
    Some((axis, selection.id.clone()))
}

pub(super) fn sketch_line_axis(
    placement: &DesignSketchPlacement,
    foot_origin: bool,
    start: &Point3,
    direction: &Vector3,
) -> Option<AxisValue> {
    let origin = crate::design::face_resolve::placement_point(placement, foot_origin, start);
    let direction = crate::design::face_resolve::placement_vector(placement, direction);
    Some(AxisValue {
        origin: cadmpeg_ir::units::FinitePoint3::new(origin)?,
        direction: cadmpeg_ir::units::UnitVector3::normalized_by_reciprocal(direction)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::design::profiles::{NonEmpty, PlanarProfileRef};
    use crate::design::sketches::{Sketch, SketchEntity, SketchFrame, SketchGeometry};
    use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
    use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
    use cadmpeg_ir::math::Point2;

    #[test]
    fn runs_against_returns_none_when_a_profile_spline_straddles_the_axis() {
        let sketch_id = SketchId::mint("f3d:test:sketch#1").expect("sketch id");
        let line_id = SketchEntityId::mint("f3d:test:sketch-entity#1").expect("line id");
        let spline_id = SketchEntityId::mint("f3d:test:sketch-entity#2").expect("spline id");
        let sketch = Sketch {
            id: sketch_id.clone(),
            name: None,
            visible: None,
            frame: SketchFrame::new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .expect("frame"),
            origin: None,
            profiles: Vec::new(),
            native_ref: None,
        };
        let line = SketchEntity::new(
            line_id.clone(),
            sketch_id.clone(),
            SketchGeometry::line(Point2::new(5.0, 0.0), Point2::new(5.0, 10.0)).expect("line"),
        );
        let nurbs = PcurveNurbs::from_lanes(
            2,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            vec![
                Point2::new(1.0, 0.0),
                Point2::new(-1.0, 5.0),
                Point2::new(1.0, 10.0),
            ],
            None,
            false,
        )
        .expect("spline");
        let spline = SketchEntity::new(
            spline_id.clone(),
            sketch_id.clone(),
            SketchGeometry::Curve(PlanarCurve::Nurbs(nurbs)),
        );
        let profile = PlanarProfileRef::SketchEntities {
            sketch: sketch_id,
            entities: NonEmpty::try_from(vec![line_id, spline_id]).expect("non-empty"),
        };
        assert_eq!(
            runs_against(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 1.0, 0.0),
                &sketch,
                &profile,
                &[line, spline],
                false,
                (1.0e-6, 1.0e-6),
            ),
            None
        );
    }
}
