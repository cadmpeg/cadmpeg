// SPDX-License-Identifier: Apache-2.0
//! Revolve projection and revolve axis binding.

use crate::design::decode::operands::entity_selections::entity_selection_matches_curve;
use crate::design::feature_project::unique_feature_match;
use crate::design::geometry::sketch_geometry_parameter_range;
use crate::design::sketches::SketchGeometry;
use crate::ids;
use crate::ids::native_stream;
use crate::records::feature::scope::DesignParameterScope;
use crate::records::sketch_geometry::SketchCurveGeometry;
use crate::records::sketch_geometry::SketchCurveIdentity;
use crate::records::sketch_placement::DesignSketchPlacement;
use crate::records::topology::construction::DesignConstructionOperandGroup;
use crate::records::topology::edge_identity::DesignEdgeOperand;
use cadmpeg_ir::design::construction::AxisValue;
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::math::Vector3;

/// The records that show which line an axis operand names.
pub(crate) struct AxisSources<'a> {
    pub(crate) edges: &'a [DesignEdgeOperand],
    pub(crate) entities:
        &'a [crate::records::topology::entity_selection::DesignEntitySelectionOperand],
    pub(crate) placements: &'a [DesignSketchPlacement],
    pub(crate) curves: &'a [SketchCurveIdentity],
    pub(crate) foot_origin: &'a std::collections::BTreeSet<String>,
    pub(crate) types: &'a [crate::records::entity_header::SegmentType],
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

/// The line that the edge, the sketch line or the origin axis of an axis
/// operand lies on, and the operand that names it.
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
    face_operands: &'a [crate::records::topology::face::DesignFaceOperand],
) -> Option<&'a crate::records::topology::face::DesignFaceOperand> {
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

/// A curve that bounds a profile, and the parameters of the part of it that
/// does so. `None` states the whole curve.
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
                    add_loop(loops.outer())?;
                    for index in loops.holes() {
                        add_loop(*index)?;
                    }
                }
            }
            for region in regions {
                if let SketchProfileRegion::Trimmed {
                    outer_boundary,
                    hole_boundaries,
                } = region
                {
                    entities.extend(
                        outer_boundary
                            .iter()
                            .chain(hole_boundaries.iter().flatten())
                            .map(|use_| (&use_.entity, Some(use_.parameter_range.endpoints()))),
                    );
                }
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
    let mut points = Vec::new();
    for (entity_id, piece) in selected_revolve_profile_parts(profile, sketch)? {
        let entity = sketch_entities
            .iter()
            .find(|entity| entity.id() == entity_id)?;
        points.extend(placed_sample_points(sketch, entity, piece)?);
    }
    runs_against_plane(
        (axis_origin, direction),
        sketch.frame.normal.get(),
        points,
        reversed,
        (linear_tolerance, angular_tolerance),
    )
}

/// The sample points of the part `piece` of a curve of `sketch`, or of the
/// whole curve, in model space.
fn placed_sample_points(
    sketch: &crate::design::sketches::Sketch,
    entity: &crate::design::sketches::SketchEntity,
    piece: Option<[f64; 2]>,
) -> Option<Vec<Point3>> {
    let crate::design::sketches::SketchFrame {
        origin,
        normal,
        u_axis,
    } = sketch.frame;
    let u_axis = u_axis.get().unit()?;
    let v_axis = normal.get().unit()?.cross(u_axis);
    let placed = |point: cadmpeg_ir::math::Point2| {
        origin
            .get()
            .translated(u_axis, point.u)
            .translated(v_axis, point.v)
    };
    let points = revolve_profile_sample_points(&entity.geometry, piece);
    Some(points.into_iter().map(placed).collect())
}

/// Whether `axis` runs against the turn of a profile that lies on the side of
/// the axis where most of `curves` lie. `None` when neither side has more
/// curves or the axis is not parallel to the sketch plane.
pub(crate) fn leans_against<'a>(
    axis: (Point3, Vector3),
    sketch: &crate::design::sketches::Sketch,
    curves: impl IntoIterator<Item = &'a crate::design::sketches::SketchEntity>,
    reversed: bool,
    tolerances: (f64, f64),
) -> Option<bool> {
    let normal = sketch.frame.normal.get();
    let (mut against, mut along) = (0_usize, 0_usize);
    for curve in curves {
        let points = placed_sample_points(sketch, curve, None)?;
        match runs_against_plane(axis, normal, points, reversed, tolerances) {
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
    // In-plane and perpendicular to the axis: its sign names the profile side.
    let across = normal.cross(direction);
    let mut positive_side = None;
    for point in points {
        let offset = point.vector_from(axis_origin).dot(across);
        // A profile can touch its axis; only points off the axis name a side.
        if offset.abs() <= linear_tolerance {
            continue;
        }
        if *positive_side.get_or_insert(offset > 0.0) != (offset > 0.0) {
            return None;
        }
    }
    Some(positive_side? == reversed)
}

/// Sketch points that show on which side of an axis the part `piece` of a
/// profile curve lies, or the whole curve: the ends and the middle of the
/// part, which can end on the axis, and the center of a whole circle. Curves
/// other than lines, arcs and circles contribute no point.
fn revolve_profile_sample_points(
    geometry: &SketchGeometry,
    piece: Option<[f64; 2]>,
) -> Vec<cadmpeg_ir::math::Point2> {
    use cadmpeg_ir::math::Point2;

    let SketchGeometry::Curve(curve) = geometry else {
        return Vec::new();
    };
    if let (PlanarCurve::Circle { center, .. }, None) = (curve, piece) {
        return vec![center.get()];
    }
    let Some([start, end]) = piece.or_else(|| sketch_geometry_parameter_range(geometry)) else {
        return Vec::new();
    };
    let point = |at: f64| match curve {
        PlanarCurve::Line { start, end } => Some(Point2::new(
            start.u + at * (end.u - start.u),
            start.v + at * (end.v - start.v),
        )),
        PlanarCurve::Circle { center, radius } | PlanarCurve::Arc { center, radius, .. } => {
            Some(Point2::new(
                center.u + radius.get() * at.cos(),
                center.v + radius.get() * at.sin(),
            ))
        }
        _ => None,
    };
    [start, (start + end) * 0.5, end]
        .into_iter()
        .filter_map(point)
        .collect()
}

/// The axis of the analytic face that an axis operand selects in the history.
pub(crate) fn face_axis(
    scope: &DesignParameterScope,
    group: &DesignConstructionOperandGroup,
    member: u32,
    entity_selection_operands: &[crate::records::topology::entity_selection::DesignEntitySelectionOperand],
    face_operands: &[crate::records::topology::face::DesignFaceOperand],
    (faces, surfaces): (
        &[cadmpeg_ir::topology::Face],
        &[cadmpeg_ir::geometry::Surface],
    ),
    design_types: &[crate::records::entity_header::SegmentType],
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
                        crate::history_records::same_axis_line(
                            (first.origin.get(), first.direction),
                            (axis.origin.get(), axis.direction),
                        )
                    })
                })
                .then_some(first)
        });
    match (entity_axis, recipe_axis) {
        (Some(entity), Some(recipe))
            if crate::history_records::same_axis_line(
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

/// Resolve a Revolve axis selection that names a Design Geometry origin axis.
///
/// The type table identifies the origin axis, and no Sketch placement in the
/// stream owns its identity. A body edge or face axis is a recipe operand, so
/// an ASM topology identity with the same value is a different entity.
pub(super) fn design_geometry_axis_selection(
    scope: &DesignParameterScope,
    axis_group: &DesignConstructionOperandGroup,
    axis_member: u32,
    entity_selection_operands: &[crate::records::topology::entity_selection::DesignEntitySelectionOperand],
    placements: &[DesignSketchPlacement],
    design_types: &[crate::records::entity_header::SegmentType],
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
    entity_selection_operands: &[crate::records::topology::entity_selection::DesignEntitySelectionOperand],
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
    let owner_reference = u32::try_from(selection.primary_identity).ok()?;
    let placement = unique_feature_match(placements.iter().filter(|placement| {
        native_stream(&placement.id) == Some(stream)
            && placement.entity_id.suffix() == selection.primary_identity
    }))?;
    let curve = unique_feature_match(curve_identities.iter().filter(|curve| {
        native_stream(&curve.id) == Some(stream)
            && curve.owner_reference == Some(owner_reference)
            && entity_selection_matches_curve(selection, curve)
    }))?;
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

/// The revolution axis along a sketch line, in model space.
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
