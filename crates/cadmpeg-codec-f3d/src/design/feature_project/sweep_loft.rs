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

pub(crate) fn loft_groups<'a>(
    construction: &crate::records::feature::path_features::DesignLoftConstruction,
    groups: &[&'a DesignConstructionOperandGroup],
) -> Result<LoftGroups<'a>, &'static str> {
    let group = |record_index: u32| {
        unique_feature_match(
            groups
                .iter()
                .copied()
                .filter(|group| group.record_index == record_index),
        )
    };
    let mut sections = Vec::new();
    for record in &construction.section_records {
        let section = record
            .checked_add(1)
            .and_then(group)
            .ok_or("a section-list entry names no construction-operand group of the scope")?;
        if !LOFT_SECTION_ROLES.contains(&section.role()) {
            return Err("a section group has a role outside the section roles");
        }
        sections.push(section);
    }
    if sections.len() < 2 {
        return Err("the section list names fewer than two sections");
    }
    let centerline = construction
        .reference_target
        .map(u32::try_from)
        .transpose()
        .map_err(|_| "the offset-33 reference target is not a record index")?;
    let guide = |record: u32| {
        let guide = group(record)
            .ok_or("a rail or centerline names no construction-operand group of the scope")?;
        if LOFT_RAIL_ROLES.contains(&guide.role()) {
            Ok(guide)
        } else {
            Err("a rail or centerline group has a role outside the rail roles")
        }
    };
    let rails = construction
        .rail_groups
        .iter()
        .copied()
        .map(guide)
        .collect::<Result<Vec<_>, _>>()?;
    let centerline = centerline.map(guide).transpose()?;
    let named = sections
        .iter()
        .chain(&rails)
        .chain(&centerline)
        .map(|group| group.record_index)
        .collect::<FastSet<_>>();
    if named.len() != sections.len() + rails.len() + usize::from(centerline.is_some()) {
        return Err("two list entries name one group");
    }
    let bodies = groups
        .iter()
        .filter(|group| !named.contains(&group.record_index))
        .collect::<Vec<_>>();
    if bodies.len() != usize::from(construction.operation != DesignExtrudeOperation::NewBody)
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

pub(super) fn spatial_sketch_entity_endpoints(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    entity: &crate::design::sketches::SpatialSketchEntity,
) -> Result<Option<[Point3; 2]>, CodecError> {
    match &entity.geometry {
        SpatialSketchGeometry::Line { start, end } => Ok(Some([start.get(), end.get()])),
        SpatialSketchGeometry::Arc {
            center,
            normal,
            reference_direction,
            radius,
            start_angle,
            end_angle,
        } => {
            let normal = normal.as_raw();
            let reference_direction = reference_direction.as_raw();
            let transverse = normal.cross(*reference_direction);
            let at = |angle: f64| {
                center.translated(
                    reference_direction.scale(angle.cos()) + transverse.scale(angle.sin()),
                    radius.get(),
                )
            };
            Ok(Some([at(start_angle.get()), at(end_angle.get())]))
        }
        SpatialSketchGeometry::Ellipse {
            center,
            normal,
            reference_direction,
            radii,
            range: Some(range),
        } => {
            let major = *reference_direction.as_raw();
            let minor = normal.as_raw().cross(major);
            Ok(Some(range.map(|parameter| {
                let (sin, cos) = parameter.get().sin_cos();
                center.translated(
                    major.scale(radii.major().get() * cos) + minor.scale(radii.minor().get() * sin),
                    1.0,
                )
            })))
        }
        SpatialSketchGeometry::Nurbs { curve } if !curve.periodic() => {
            let Ok(degree) = usize::try_from(curve.degree()) else {
                return Ok(None);
            };
            let start = curve.knots()[degree];
            let end = curve.knots()[curve.pole_count()];
            let Some(first) =
                cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
                    cadmpeg_ir::eval::decode::nurbs_curve_point_at(ctx, curve, start),
                )?)?
            else {
                return Ok(None);
            };
            let Some(last) =
                cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
                    cadmpeg_ir::eval::decode::nurbs_curve_point_at(ctx, curve, end),
                )?)?
            else {
                return Ok(None);
            };
            Ok(Some([first.get(), last.get()]))
        }
        _ => Ok(None),
    }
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
                if let Some(ends) = spatial_sketch_entity_endpoints(ctx, entity)? {
                    edges.push((entity, ends));
                }
            }
        }
    }
    let close = |a: Point3, b: Point3| (a.x - b.x).hypot(a.y - b.y).hypot(a.z - b.z) <= tolerance;
    let mut unused = FastSet::default();
    for index in 0..edges.len() {
        unused.insert(index);
    }
    loop {
        if !budget.charge_by(unused.len()) {
            return Ok(None);
        }
        let Some(&first) = unused
            .iter()
            .min_by(|a, b| edges[**a].0.id().cmp(edges[**b].0.id()))
        else {
            break;
        };
        unused.remove(&first);
        let mut uses = Vec::new();
        uses.push((first, false));
        let start = edges[first].1[0];
        let mut end = edges[first].1[1];
        while !close(end, start) {
            if !budget.charge_by(unused.len()) {
                return Ok(None);
            }
            let mut candidate = None;
            let mut ambiguous = false;
            for &index in &unused {
                let [candidate_start, candidate_end] = edges[index].1;
                let match_ = if close(end, candidate_start) {
                    Some((index, false))
                } else if close(end, candidate_end) {
                    Some((index, true))
                } else {
                    None
                };
                if let Some(match_) = match_ {
                    if candidate.replace(match_).is_some() {
                        ambiguous = true;
                        break;
                    }
                }
            }
            if ambiguous {
                break;
            }
            let Some(next) = candidate else {
                break;
            };
            unused.remove(&next.0);
            uses.push(next);
            end = if next.1 {
                edges[next.0].1[0]
            } else {
                edges[next.0].1[1]
            };
        }
        if !budget.charge_by(edges.len()) {
            return Ok(None);
        }
        let start_degree = edges
            .iter()
            .filter(|(_, [edge_start, edge_end])| {
                close(*edge_start, start) || close(*edge_end, start)
            })
            .count();
        if !close(end, start) || uses.len() < 3 || start_degree != 2 {
            continue;
        }
        let point_for = |(index, reversed): &(usize, bool)| edges[*index].1[usize::from(*reversed)];
        let origin = point_for(&uses[0]);
        let mut normal = Vector3::new(0.0, 0.0, 0.0);
        for pair in uses[1..].windows(2) {
            let a = point_for(&pair[0]).vector_from(origin);
            let b = point_for(&pair[1]).vector_from(origin);
            normal = normal + a.cross(b);
        }
        let normal_length = normal.norm();
        let first_end = edges[uses[0].0].1[1];
        let u = first_end.vector_from(origin);
        let u_length = u.norm();
        if normal_length <= tolerance || u_length <= tolerance {
            continue;
        }
        normal = normal.scale(1.0 / normal_length);
        let u_axis = u.scale(1.0 / u_length);
        if uses
            .iter()
            .any(|use_| point_for(use_).vector_from(origin).dot(normal).abs() > tolerance)
        {
            continue;
        }
        let mut boundary = Vec::new();
        for (index, reversed) in uses {
            boundary.push(SpatialSketchEntityUse {
                entity: edges[index].0.id().clone(),
                reversed,
            });
        }
        if let Some(profile) = SpatialSketchProfile::new(origin, normal, u_axis, boundary) {
            profiles.push(profile);
        }
    }
    profiles.sort_by(|a, b| a.boundary[0].entity.cmp(&b.boundary[0].entity));
    Ok(Some(profiles))
}
