// SPDX-License-Identifier: Apache-2.0
//! Sweep and loft projection.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::design::sketches::{
    SpatialSketchEntityUse, SpatialSketchGeometry, SpatialSketchProfile,
};

use crate::design::feature_project::unique_feature_match;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::history_records::fast_map::FastSet;
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeOperation;
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup;
use cadmpeg_f3d_native::records::topology::extrude_selection::DesignOperandRole;
use cadmpeg_f3d_native::records::topology::sketch_profile::DesignSketchProfileOperand;
use cadmpeg_ir::design::regions::chains::{bounds_area, loops};
use cadmpeg_ir::math::point_grid::PointGrid;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::math::Vector3;

pub(crate) const LOFT_SECTION_ROLES: [DesignOperandRole; 4] = [
    DesignOperandRole::PROFILE,
    DesignOperandRole::ROLE_0X43,
    DesignOperandRole::ROLE_0X5,
    DesignOperandRole::ROLE_0X21,
];

pub(crate) const LOFT_RAIL_ROLES: [DesignOperandRole; 2] =
    [DesignOperandRole::ROLE_0X5, DesignOperandRole::ROLE_0X7];

/// The operand groups of a Sweep, by what they hold.
pub(crate) struct SweepGroups<'a> {
    /// The PROFILE groups. With a guide surface, the group that holds only the
    /// stored carrier record is not one of them.
    pub(crate) sections: Vec<&'a DesignConstructionOperandGroup>,
    /// The path, then the guide rail. A Sweep has no more than these two.
    pub(crate) paths: Vec<&'a DesignConstructionOperandGroup>,
    pub(crate) guide_surfaces: Vec<&'a DesignConstructionOperandGroup>,
    pub(crate) bodies: Vec<&'a DesignConstructionOperandGroup>,
}

pub(crate) fn sweep_groups<'a>(
    groups: &[&'a DesignConstructionOperandGroup],
    carrier: Option<u32>,
) -> SweepGroups<'a> {
    let of = |roles: &[DesignOperandRole]| {
        groups
            .iter()
            .copied()
            .filter(|group| roles.contains(&group.role()))
            .collect::<Vec<_>>()
    };
    let guide_surfaces = of(&[DesignOperandRole::FACES]);
    let mut sections = of(&[DesignOperandRole::PROFILE]);
    if !guide_surfaces.is_empty() {
        sections.retain(|group| !carrier.is_some_and(|carrier| group.holds_only(carrier)));
    }
    SweepGroups {
        sections,
        paths: of(&[DesignOperandRole::ROLE_0X5]),
        guide_surfaces,
        bodies: of(&[DesignOperandRole::BODIES_A, DesignOperandRole::BODIES_B]),
    }
}

/// The sketch-profile operand that is the sole member of `group`: `carrier`, or
/// else the operand that the group holds.
pub(crate) fn sole_profile_operand<'o>(
    carrier: Option<&'o DesignSketchProfileOperand>,
    group: &'o DesignConstructionOperandGroup,
) -> Option<&'o DesignSketchProfileOperand> {
    carrier
        .or(group.sketch_profile.as_ref())
        .filter(|operand| group.holds_only(operand.record_index))
}

pub(crate) struct LoftGroups<'a> {
    pub(crate) sections: Vec<&'a DesignConstructionOperandGroup>,
    pub(crate) rails: Vec<&'a DesignConstructionOperandGroup>,
    pub(crate) centerline: Option<&'a DesignConstructionOperandGroup>,
}

pub(crate) fn loft_groups<'a>(
    construction: &cadmpeg_f3d_native::records::feature::path_features::DesignLoftConstruction,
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
        entries = entries
            .checked_add(1_usize)
            .ok_or("loft group entry count overflow")?;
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
            record.checked_add(1_u32).ok_or(no_section)?,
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
            cadmpeg_ir::geometry::nurbs::nurbs_domain_knots(
                curve.degree(),
                curve.knots(),
                curve.pole_count(),
            )
        }
        _ => None,
    }
}

fn spatial_curve_point(
    ctx: &DecodeContext<'_>,
    geometry: &SpatialSketchGeometry,
    at: f64,
) -> Result<Option<Point3>, CodecError> {
    if let Some(point) = geometry.conic_point(at) {
        return Ok(Some(point));
    }
    match geometry {
        SpatialSketchGeometry::Nurbs { curve } => Ok(cadmpeg_ir::eval::finite_or_refusal(
            cadmpeg_ir::eval::decode::outer_refusal(
                cadmpeg_ir::eval::decode::nurbs_curve_point_at(ctx, curve, at),
            )?,
        )?
        .map(cadmpeg_ir::scalar::FinitePoint3::get)),
        _ => Ok(None),
    }
}

pub(in crate::design) fn spatial_sketch_entity_endpoints(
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
    let points = edges.iter().flat_map(|(_, ends)| *ends);
    let joints = PointGrid::<Point3, 3>::of(tolerance, points).joints();
    let ends = joints
        .chunks_exact(2)
        .map(|ends| [ends[0], ends[1]])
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
            let cross = a.cross(b);
            normal = Vector3::new(normal.x + cross.x, normal.y + cross.y, normal.z + cross.z);
        }
        let normal_length = normal.norm();
        let max_distance = points[1..]
            .iter()
            .map(|point| point.vector_from(origin).norm())
            .fold(0.0_f64, f64::max);
        let u = edges[uses[0].curve].1[1].vector_from(origin);
        let u_length = u.norm();
        if max_distance <= tolerance
            || normal_length <= tolerance * max_distance
            || u_length <= tolerance
        {
            continue;
        }
        normal = normal.scale(1.0 / normal_length);
        let u_axis = u.scale(1.0 / u_length);
        let on_plane = |point: Point3| point.vector_from(origin).dot(normal).abs() <= tolerance;
        let curve_planar = uses.iter().all(|link| match &edges[link.curve].0.geometry {
            SpatialSketchGeometry::Line { .. } => true,
            SpatialSketchGeometry::Circle {
                center, normal: n, ..
            }
            | SpatialSketchGeometry::Arc {
                center, normal: n, ..
            }
            | SpatialSketchGeometry::Ellipse {
                center, normal: n, ..
            } => {
                on_plane(center.get())
                    && n.as_raw().cross(normal).norm()
                        <= crate::design::curve_offset::EPS_PARALLEL_LINE
            }
            SpatialSketchGeometry::Nurbs { curve } => curve
                .control_points()
                .into_iter()
                .all(|pole| on_plane(pole.get())),
            _ => false,
        });
        if !curve_planar || points.iter().copied().any(|point| !on_plane(point)) {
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
