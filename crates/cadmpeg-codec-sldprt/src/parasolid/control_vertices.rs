// SPDX-License-Identifier: Apache-2.0
//! The curve of the wire body that a feature stores as its construction curve.

use crate::sole::sole;
use std::collections::BTreeMap;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::error::readable;
use cadmpeg_core::CodecError;
use cadmpeg_ir::eval::{nurbs_curve_point_at_with_basis, EvaluationFailure};
use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::Magnification;
use cadmpeg_parasolid::geometry::nurbs::{b_curve_of, read_curve_fields, BCurve};
use cadmpeg_parasolid::records::node_type::{BODY, B_CURVE};
use cadmpeg_parasolid::records::primary::Node;
use cadmpeg_parasolid::records::PrimaryRecords;

const WIRE_BODY: u8 = 2;
const NULL: u32 = 1;

#[cfg_attr(test, derive(Debug))]
pub(crate) enum ConstructionCurve {
    Spline(NurbsCurve),
    Vertices(Vec<Point3>),
}

impl ConstructionCurve {
    pub(crate) fn sample(
        self,
        ctx: &DecodeContext<'_>,
        per_span: u32,
    ) -> Result<Vec<Point3>, CodecError> {
        let curve = match self {
            Self::Spline(curve) => curve,
            Self::Vertices(vertices) => return Ok(vertices),
        };
        let degree = usize::try_from(curve.degree())
            .map_err(|_| CodecError::malformed("SLDPRT construction curve degree overflows"))?;
        let knots = curve.knots().as_slice();
        let spans = (degree..curve.pole_rows().count())
            .filter(|&span| {
                knots
                    .get(span)
                    .zip(span.checked_add(1).and_then(|next| knots.get(next)))
                    .is_some_and(|(&a, &b)| a < b)
            })
            .collect::<Vec<_>>();
        let Some(&last) = spans.last() else {
            return Ok(curve.pole_rows().raw_points());
        };
        let basis_len = degree
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("SLDPRT construction curve degree overflows"))?;
        let mut basis =
            ctx.alloc_filled(basis_len, 0.0, "sample SLDPRT construction curve basis")?;
        let mut points = Vec::new();
        for span in spans {
            let next_span = span.checked_add(1).ok_or_else(|| {
                CodecError::malformed("SLDPRT construction curve span index overflows")
            })?;
            let steps = per_span
                .checked_add(u32::from(span == last))
                .ok_or_else(|| {
                    CodecError::malformed("SLDPRT construction curve step count overflows")
                })?;
            for step in 0..steps {
                let fraction = f64::from(step) / f64::from(per_span);
                let (Some(&knot), Some(&next_knot)) = (knots.get(span), knots.get(next_span))
                else {
                    return Ok(curve.pole_rows().raw_points());
                };
                let t = knot + (next_knot - knot) * fraction;
                match nurbs_curve_point_at_with_basis(ctx, &curve, t, &mut basis) {
                    Ok(point) => points.push(point.get()),
                    Err(EvaluationFailure::ResourceLimit(limit)) => return Err(limit.into()),
                    Err(_) => return Ok(curve.pole_rows().raw_points()),
                }
            }
        }
        Ok(points)
    }
}

pub(crate) fn construction_curve(bytes: &[u8]) -> Result<Option<ConstructionCurve>, CodecError> {
    let Some(records) = readable(PrimaryRecords::read(bytes))?.flatten() else {
        return Ok(None);
    };
    let mut nodes = BTreeMap::new();
    for node in records.nodes() {
        if nodes.insert(node.index(), node).is_some() {
            return Ok(None);
        }
    }
    Ok(
        boundary_curve(&nodes).and_then(|curve| match b_curve_of(&nodes, curve) {
            Some(BCurve::Spatial(curve)) => Some(ConstructionCurve::Spline(curve)),
            Some(BCurve::Planar(_)) => None,
            None => control_vertices(&nodes, curve).map(ConstructionCurve::Vertices),
        }),
    )
}

fn boundary_curve<'a>(nodes: &BTreeMap<u32, Node<'a>>) -> Option<Node<'a>> {
    let heads = nodes
        .values()
        .filter(|node| node.kind() == BODY && node.byte("body_type") == Some(WIRE_BODY))
        .filter_map(|body| body.pointer("boundary_curve"))
        .filter(|head| *head != NULL);
    let curve = *nodes.get(&sole(heads)?)?;
    (curve.kind() == B_CURVE && curve.pointer("next")? == NULL).then_some(curve)
}

fn control_vertices(nodes: &BTreeMap<u32, Node<'_>>, curve: Node<'_>) -> Option<Vec<Point3>> {
    let data = nodes.get(&curve.pointer("nurbs")?)?;
    let desc = read_curve_fields(*data)?;
    let count = desc.vertex_count;
    let values = nodes.get(&desc.vertices)?.reals("vertices")?;
    if desc.rational
        || desc.vertex_dim != 3
        || count.checked_mul(3)? != values.len()
        || usize::from(desc.degree) >= count
    {
        return None;
    }
    let scale = Magnification::MILLIMETERS_PER_METER.get();
    values
        .chunks_exact(3)
        .filter_map(|xyz| {
            let [x, y, z] = xyz else {
                return None;
            };
            Some(Point3::new(*x * scale, *y * scale, *z * scale))
        })
        .map(|point| point.is_finite().then_some(point))
        .collect()
}

#[cfg(test)]
mod tests;
