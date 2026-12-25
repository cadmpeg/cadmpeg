// SPDX-License-Identifier: Apache-2.0
//! The curve of the wire body that a feature stores as its construction curve.

use std::collections::BTreeMap;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::eval::{nurbs_curve_point_at_with_basis, EvaluationFailure};
use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::Magnification;
use cadmpeg_parasolid::geometry::nurbs::{b_curve_of, BCurve};
use cadmpeg_parasolid::records::node_type::{BODY, B_CURVE};
use cadmpeg_parasolid::records::primary::Node;
use cadmpeg_parasolid::records::PrimaryRecords;

/// The `body_type` of a wire body.
const WIRE_BODY: u8 = 2;
/// The pointer that names no node.
const NULL: u32 = 1;

/// A construction curve.
#[cfg_attr(test, derive(Debug))]
pub(crate) enum ConstructionCurve {
    /// The stated spline.
    Spline(NurbsCurve),
    /// The control vertices of a spline whose knot vector the stream does not
    /// state.
    Vertices(Vec<Point3>),
}

impl ConstructionCurve {
    /// Points on the stated curve: the end points and `per_span` points in each
    /// non-empty knot span. The control vertices where the stream states no
    /// valid knot vector.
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
            .filter(|&span| knots[span] < knots[span + 1])
            .collect::<Vec<_>>();
        let Some(&last) = spans.last() else {
            return Ok(curve.pole_rows().raw_points());
        };
        let mut basis =
            ctx.alloc_filled(degree + 1, 0.0, "sample SLDPRT construction curve basis")?;
        let mut points = Vec::new();
        for span in spans {
            let steps = per_span + u32::from(span == last);
            for step in 0..steps {
                let fraction = f64::from(step) / f64::from(per_span);
                let t = knots[span] + (knots[span + 1] - knots[span]) * fraction;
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

/// The one B-spline curve on the boundary of the one wire body of `bytes`.
pub(crate) fn construction_curve(bytes: &[u8]) -> Result<Option<ConstructionCurve>, CodecError> {
    let records = match PrimaryRecords::read(bytes) {
        Ok(Some(records)) => records,
        Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
        Ok(None) | Err(_) => return Ok(None),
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

/// The one node of the boundary curve list of the one wire body with such a
/// list.
fn boundary_curve<'a>(nodes: &BTreeMap<u32, Node<'a>>) -> Option<Node<'a>> {
    let mut heads = nodes
        .values()
        .filter(|node| node.kind() == BODY && node.byte("body_type") == Some(WIRE_BODY))
        .filter_map(|body| body.pointer("boundary_curve"))
        .filter(|head| *head != NULL);
    let head = heads.next()?;
    let curve = *nodes.get(&head)?;
    (heads.next().is_none() && curve.kind() == B_CURVE && curve.pointer("next")? == NULL)
        .then_some(curve)
}

/// The control vertices, in millimetres, of a non-rational space curve.
fn control_vertices(nodes: &BTreeMap<u32, Node<'_>>, curve: Node<'_>) -> Option<Vec<Point3>> {
    let data = nodes.get(&curve.pointer("nurbs")?)?;
    let count = usize::try_from(data.integer("n_vertices")?).ok()?;
    let values = nodes
        .get(&data.pointer("bspline_vertices")?)?
        .reals("vertices")?;
    if data.logical("rational")?
        || data.short("vertex_dim")? != 3
        || count.checked_mul(3)? != values.len()
        || usize::from(data.short("degree")?) >= count
    {
        return None;
    }
    let scale = Magnification::MILLIMETERS_PER_METER.get();
    values
        .chunks_exact(3)
        .map(|xyz| Point3::new(xyz[0] * scale, xyz[1] * scale, xyz[2] * scale))
        .map(|point| point.is_finite().then_some(point))
        .collect()
}

#[cfg(test)]
mod tests;
