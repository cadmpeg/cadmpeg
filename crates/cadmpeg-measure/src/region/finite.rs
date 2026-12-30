// SPDX-License-Identifier: Apache-2.0
//! Regions on a NURBS carrier's finite parameter domain.
//!
//! - No ring loop: the face covers the whole domain (`whole_surface`).
//! - A curve-bounded construction with an implicit outer boundary: the
//!   domain is the outer boundary and every loop is a hole
//!   (`domain_exterior`).
//! - Classified loops: the classified outer loop excludes a domain-supplied
//!   exterior, so the planar rule decides the region (`nesting`).
//! - Unspecified loops: the region lies on the left of every loop, after
//!   each loop is reversed when the declared normal is reversed
//!   (`declared_orientation`). Its indicator is the sum of the oriented
//!   loops' winding numbers plus a constant `c`, which is 1 when the region
//!   reaches the domain's natural edges and 0 otherwise; a point just left
//!   of a loop is a member and fixes `c`.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_ir::topology::{Face, FaceLoops};

use super::{
    degenerate, invalid, planar, ring_loops, winding_number, LoopRegion, LoopShape, Region,
};
use crate::boundary::ResolvedFace;
use crate::canonical::surface::Chart;
use crate::failure::{Measure, MeasureFailure};
use crate::reason::UnavailableReason;
use crate::report::{Classification, LoopRole, NormalReading, RegionRule};
use crate::tolerance::MEMBER_OFFSET_RELATIVE;

pub(super) fn classify(
    face: &Face,
    chart: &Chart<'_>,
    resolved: &ResolvedFace<'_>,
    shapes: &[Option<LoopShape>],
    v_tolerance: f64,
    input: &super::RegionInput<'_, '_>,
) -> Measure<Region> {
    let context = input.context;
    let Some(domain) = chart.domain() else {
        return Err(invalid("the carrier has no finite domain"));
    };
    let rings = ring_loops(resolved)?;
    let base = domain[1][0];
    let mut vertex_loops = vec![
        LoopRegion {
            role: LoopRole::Vertex,
            factor: 0.0,
        };
        resolved.loops.len()
    ];
    let seam_domain = chart.periods().iter().all(Option::is_some)
        && rings.iter().all(|(index, ring)| {
            ring.pieces.iter().enumerate().all(|(position, piece)| {
                piece.synthesized()
                    || input
                        .seams
                        .get(*index)
                        .and_then(|seams| seams.get(position))
                        .copied()
                        .unwrap_or(false)
            })
        });
    if rings.is_empty() || seam_domain {
        for (index, _) in &rings {
            vertex_loops[*index].role = LoopRole::Domain;
        }
        return Ok(Region {
            rule: RegionRule::WholeSurface,
            loops: vertex_loops,
            base,
            classification: Classification::Unspecified,
            apex: None,
            exterior: 1.0,
            closed: None,
        });
    }
    if matches!(chart.periods(), [Some(_), None] | [None, Some(_)]) && !context.implicit_outer {
        return super::periodic::classify(face, chart, resolved, shapes, v_tolerance);
    }
    if chart.periods().iter().any(Option::is_some) {
        return Err(MeasureFailure::unavailable(
            UnavailableReason::RegionDomainUnsupported,
            Some(face.id.as_str()),
            "regions bounded by loops on a periodic NURBS domain are not classified in this build",
        ));
    }
    let mut members: Vec<(usize, &LoopShape)> = Vec::new();
    for (index, resolved_loop) in &rings {
        let Some(Some(shape)) = shapes.get(*index) else {
            return Err(invalid("a loop has no parameter-plane polyline"));
        };
        if resolved_loop.net_shift != [0, 0] {
            return Err(invalid("a loop wraps a finite domain"));
        }
        if degenerate(shape) {
            return Err(MeasureFailure::unavailable(
                UnavailableReason::BoundaryLoopDegenerate,
                Some(resolved.loops[*index].face_loop.id.as_str()),
                "a ring loop encloses no area relative to its own size",
            ));
        }
        members.push((*index, shape));
    }
    if context.implicit_outer {
        let mut loops = vertex_loops;
        for (position, (index, shape)) in members.iter().enumerate() {
            let next = position
                .checked_add(1_usize)
                .ok_or_else(|| invalid("member index overflow"))?;
            for (_, other_shape) in members.iter().skip(next) {
                if super::contains_sample(shape, other_shape)
                    || super::contains_sample(other_shape, shape)
                {
                    return Err(invalid("one hole contains another"));
                }
            }
            loops[*index] = LoopRegion {
                role: LoopRole::Inner,
                factor: if shape.integral.value > 0.0 {
                    -1.0
                } else {
                    1.0
                },
            };
        }
        return Ok(Region {
            rule: RegionRule::DomainExterior,
            loops,
            base,
            classification: Classification::Unspecified,
            apex: None,
            exterior: 1.0,
            closed: None,
        });
    }
    if matches!(face.loops, FaceLoops::Classified { .. }) {
        let mut region = planar(face, resolved, shapes)?;
        region.base = base;
        return Ok(region);
    }
    let sign = match context.declared {
        NormalReading::Reversed => -1.0,
        _ => 1.0,
    };
    let mut loops = vertex_loops;
    for (index, shape) in &members {
        let counterclockwise = shape.integral.value * sign > 0.0;
        loops[*index] = LoopRegion {
            role: if counterclockwise {
                LoopRole::Outer
            } else {
                LoopRole::Inner
            },
            factor: sign,
        };
    }
    let exterior = exterior_constant(&members, sign)?;
    Ok(Region {
        rule: RegionRule::DeclaredOrientation,
        loops,
        base,
        classification: Classification::Unspecified,
        apex: None,
        exterior,
        closed: None,
    })
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct FiniteContext {
    pub(crate) implicit_outer: bool,
    pub(crate) declared: NormalReading,
}

fn exterior_constant(members: &[(usize, &LoopShape)], sign: f64) -> Measure<f64> {
    let size = members
        .iter()
        .map(|(_, shape)| polyline_size(&shape.points))
        .fold(0.0, f64::max);
    let mut segments = Vec::new();
    for (_, shape) in members {
        for (&a, &b) in shape.points.iter().zip(shape.points.iter().cycle().skip(1)) {
            // Each loop has its region on the left once it runs this way.
            segments.push(if sign < 0.0 { (b, a) } else { (a, b) });
        }
    }
    let point = super::longest_clear_left_points(&segments, |_| MEMBER_OFFSET_RELATIVE * size)
        .next()
        .ok_or_else(|| invalid("no side of a loop is clear of the other loops"))?;
    let mut winding = 0.0;
    for (_, shape) in members {
        let count = winding_number(&shape.points, point);
        let Some(count) = cadmpeg_core::convert::f64_from_i64(count) else {
            return Err(invalid("a winding number left the finite range"));
        };
        winding += sign * count;
    }
    let exterior = 1.0 - winding;
    if exterior == 0.0 || exterior == 1.0 {
        Ok(exterior)
    } else {
        Err(invalid("the loops' declared sides contradict each other"))
    }
}

fn polyline_size(points: &[[f64; 2]]) -> f64 {
    let [low, high] = cadmpeg_ir::numeric::planar::bounds(points);
    (high[0] - low[0]).hypot(high[1] - low[1])
}
