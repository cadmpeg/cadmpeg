// SPDX-License-Identifier: Apache-2.0
//! Sweep and loft projection.

use crate::design::sketches::{
    SpatialSketchEntityUse, SpatialSketchGeometry, SpatialSketchProfile,
};

use crate::design::feature_project::unique_feature_match;
use crate::history_records::fast_map::FastSet;
use crate::records::feature::extrude::DesignExtrudeOperation;
use crate::records::topology::construction::DesignConstructionOperandGroup;
use crate::records::topology::extrude_selection::DesignOperandRole;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::regions::chains::{bounds_area, loops};
use cadmpeg_ir::math::point_grid::PointGrid;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::math::Vector3;

/// The roles a group that a Loft section-list entry names can have.
pub(crate) const LOFT_SECTION_ROLES: [DesignOperandRole; 4] = [
    DesignOperandRole::PROFILE,
    DesignOperandRole::ROLE_0X43,
    DesignOperandRole::ROLE_0X5,
    DesignOperandRole::ROLE_0X21,
];

/// The roles of a group that a Loft rail-list entry or the centerline reference
/// names.
pub(crate) const LOFT_RAIL_ROLES: [DesignOperandRole; 2] =
    [DesignOperandRole::ROLE_0X5, DesignOperandRole::ROLE_0X7];

pub(crate) struct LoftGroups<'a> {
    pub(crate) sections: Vec<&'a DesignConstructionOperandGroup>,
    pub(crate) rails: Vec<&'a DesignConstructionOperandGroup>,
    /// The group that the marked reference before the scope body names.
    pub(crate) centerline: Option<&'a DesignConstructionOperandGroup>,
}

/// The groups that the section list, the rail list and the centerline
/// reference of a Loft name. Each list entry names one group, and the groups
/// that no entry names are the existing-body group of a Boolean operation. A
/// record of `unclosed` is a group of the scope whose frame does not close. It
/// can stand for any group, and the result omits it.
pub(crate) fn loft_groups<'a>(
    construction: &crate::records::feature::path_features::DesignLoftConstruction,
    groups: &[&'a DesignConstructionOperandGroup],
    unclosed: &[u32],
) -> Result<LoftGroups<'a>, &'static str> {
    let no_section = "a section-list entry names no construction-operand group of the scope";
    let mut named = FastSet::default();
    let mut entries = 0usize;
    let mut group = |record_index: u32,
                     roles: &[DesignOperandRole],
                     missing: &'static str,
                     other_role: &'static str|
     -> Result<Option<&'a DesignConstructionOperandGroup>, &'static str> {
        entries += 1;
        named.insert(record_index);
        if unclosed.contains(&record_index) {
            return Ok(None);
        }
        let group = unique_feature_match(
            groups
                .iter()
                .copied()
                .filter(|group| group.record_index == record_index),
        )
        .ok_or(missing)?;
        if roles.contains(&group.role()) {
            Ok(Some(group))
        } else {
            Err(other_role)
        }
    };
    let mut sections = Vec::new();
    for record in &construction.section_records {
        sections.extend(group(
            record.checked_add(1).ok_or(no_section)?,
            &LOFT_SECTION_ROLES,
            no_section,
            "a section group has a role outside the section roles",
        )?);
    }
    if construction.section_records.len() < 2 {
        return Err("the section list names fewer than two sections");
    }
    let centerline = construction
        .reference_target
        .map(u32::try_from)
        .transpose()
        .map_err(|_| "the offset-33 reference target is not a record index")?;
    let mut guide = |record: u32| {
        group(
            record,
            &LOFT_RAIL_ROLES,
            "a rail or centerline names no construction-operand group of the scope",
            "a rail or centerline group has a role outside the rail roles",
        )
    };
    let mut rails = Vec::new();
    for record in &construction.rail_groups {
        rails.extend(guide(*record)?);
    }
    let centerline = centerline.map(guide).transpose()?.flatten();
    if named.len() != entries {
        return Err("two list entries name one group");
    }
    let bodies = groups
        .iter()
        .filter(|group| !named.contains(&group.record_index))
        .collect::<Vec<_>>();
    // A Boolean operation on a state with no body has no body to name.
    if bodies.len() > usize::from(construction.operation != DesignExtrudeOperation::NewBody)
        || bodies.iter().any(|group| {
            !matches!(
                group.role(),
                DesignOperandRole::BODIES_A | DesignOperandRole::BODIES_B
            )
        })
    {
        return Err(
            "the groups that neither list names are not the existing-body group of the operation",
        );
    }
    Ok(LoftGroups {
        sections,
        rails,
        centerline,
    })
}

/// The angles or the knot parameters of the ends of an arc, an elliptical arc, or an open spline.
fn spatial_curve_range(geometry: &SpatialSketchGeometry) -> Option<[f64; 2]> {
    match geometry {
        SpatialSketchGeometry::Arc {
            start_angle,
            end_angle,
            ..
        } => Some([start_angle.get(), end_angle.get()]),
        SpatialSketchGeometry::Ellipse {
            range: Some(range), ..
        } => Some(range.map(cadmpeg_ir::scalar::Angle::get)),
        SpatialSketchGeometry::Nurbs { curve } if !curve.periodic() => {
            let degree = usize::try_from(curve.degree()).ok()?;
            Some([curve.knots()[degree], curve.knots()[curve.pole_count()]])
        }
        _ => None,
    }
}

/// The point of an arc, an ellipse, or a spline at an angle or a knot parameter.
fn spatial_curve_point(
    ctx: &DecodeContext<'_>,
    geometry: &SpatialSketchGeometry,
    at: f64,
) -> Result<Option<Point3>, CodecError> {
    match geometry {
        SpatialSketchGeometry::Arc {
            center,
            normal,
            reference_direction,
            radius,
            ..
        } => {
            let reference_direction = reference_direction.as_raw();
            let transverse = normal.as_raw().cross(*reference_direction);
            Ok(Some(center.translated(
                reference_direction.scale(at.cos()) + transverse.scale(at.sin()),
                radius.get(),
            )))
        }
        SpatialSketchGeometry::Ellipse {
            center,
            normal,
            reference_direction,
            radii,
            ..
        } => {
            let major = *reference_direction.as_raw();
            let minor = normal.as_raw().cross(major);
            Ok(Some(center.translated(
                major.scale(radii.major().get() * at.cos())
                    + minor.scale(radii.minor().get() * at.sin()),
                1.0,
            )))
        }
        SpatialSketchGeometry::Nurbs { curve } => Ok(cadmpeg_ir::eval::finite_or_refusal(
            cadmpeg_ir::eval::decode::outer_refusal(
                cadmpeg_ir::eval::decode::nurbs_curve_point_at(ctx, curve, at),
            )?,
        )?
        .map(cadmpeg_ir::units::FinitePoint3::get)),
        _ => Ok(None),
    }
}

fn spatial_sketch_entity_endpoints(
    ctx: &DecodeContext<'_>,
    geometry: &SpatialSketchGeometry,
) -> Result<Option<[Point3; 2]>, CodecError> {
    if let SpatialSketchGeometry::Line { start, end } = geometry {
        return Ok(Some([start.get(), end.get()]));
    }
    let Some([start, end]) = spatial_curve_range(geometry) else {
        return Ok(None);
    };
    let start = spatial_curve_point(ctx, geometry, start)?;
    let end = spatial_curve_point(ctx, geometry, end)?;
    Ok(start.zip(end).map(|(start, end)| [start, end]))
}

/// Closed profiles of one spatial sketch, or `None` when the chain search
/// exhausts `budget`.
pub(in crate::design) fn closed_spatial_sketch_profiles(
    ctx: &DecodeContext<'_>,
    entities: &[&crate::design::sketches::SpatialSketchEntity],
    tolerance: f64,
    budget: &cadmpeg_core::decode::WorkBudget,
) -> Result<Option<Vec<crate::design::sketches::SpatialSketchProfile>>, CodecError> {
    if !tolerance.is_finite() || tolerance <= 0.0 {
        return Ok(Some(Vec::new()));
    }
    let mut profiles = Vec::new();
    let mut edges = Vec::new();
    for entity in entities.iter().copied() {
        match &entity.geometry {
            SpatialSketchGeometry::Circle {
                center,
                normal,
                reference_direction,
                ..
            }
            | SpatialSketchGeometry::Ellipse {
                center,
                normal,
                reference_direction,
                range: None,
                ..
            } => {
                let boundary = vec![SpatialSketchEntityUse {
                    entity: entity.id().clone(),
                    reversed: false,
                }];
                if let Some(profile) = SpatialSketchProfile::new(
                    center.get(),
                    *normal.as_raw(),
                    *reference_direction.as_raw(),
                    boundary,
                ) {
                    profiles.push(profile);
                }
            }
            _ => {
                if let Some(ends) = spatial_sketch_entity_endpoints(ctx, &entity.geometry)? {
                    edges.push((entity, ends));
                }
            }
        }
    }
    edges.sort_by(|a, b| a.0.id().cmp(b.0.id()));
    if !budget.charge_by(edges.len()) {
        return Ok(None);
    }
    let mut joints = PointGrid::<Point3, 3>::new(tolerance);
    let ends = edges
        .iter()
        .map(|(_, ends)| ends.map(|end| joints.weld(end)))
        .collect::<Vec<_>>();
    let is_line =
        |edge: usize| matches!(edges[edge].0.geometry, SpatialSketchGeometry::Line { .. });
    for uses in loops(&ends).closed {
        if uses.len() < 2 || !bounds_area(&uses, is_line) {
            continue;
        }
        let mut points = Vec::new();
        for link in &uses {
            let (entity, ends) = &edges[link.curve];
            points.push(ends[usize::from(link.reversed)]);
            // Two joints span no plane; the middle of an arc or a spline does.
            if uses.len() == 2 {
                if let Some([start, end]) = spatial_curve_range(&entity.geometry) {
                    let middle = f64::midpoint(start, end);
                    points.extend(spatial_curve_point(ctx, &entity.geometry, middle)?);
                }
            }
        }
        let origin = points[0];
        let mut normal = Vector3::new(0.0, 0.0, 0.0);
        for pair in points[1..].windows(2) {
            let a = pair[0].vector_from(origin);
            let b = pair[1].vector_from(origin);
            normal = normal + a.cross(b);
        }
        let normal_length = normal.norm();
        let u = edges[uses[0].curve].1[1].vector_from(origin);
        let u_length = u.norm();
        if normal_length <= tolerance || u_length <= tolerance {
            continue;
        }
        normal = normal.scale(1.0 / normal_length);
        let u_axis = u.scale(1.0 / u_length);
        if points
            .iter()
            .any(|point| point.vector_from(origin).dot(normal).abs() > tolerance)
        {
            continue;
        }
        let boundary = uses
            .iter()
            .map(|link| SpatialSketchEntityUse {
                entity: edges[link.curve].0.id().clone(),
                reversed: link.reversed,
            })
            .collect();
        if let Some(profile) = SpatialSketchProfile::new(origin, normal, u_axis, boundary) {
            profiles.push(profile);
        }
    }
    profiles.sort_by(|a, b| a.boundary[0].entity.cmp(&b.boundary[0].entity));
    Ok(Some(profiles))
}
