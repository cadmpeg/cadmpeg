// SPDX-License-Identifier: Apache-2.0
//! Preserve open edge topology at the representation uncertainty.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::edge_range::{directed_range, model_curve_period, vertex_parameters};
use cadmpeg_ir::eval::{curve_endpoints_coincident, finite_or_refusal, model_curve_point_by_id};
use cadmpeg_ir::index::{ModelIndex, StandardIndex};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::topology::{Edge, IncreasingParameterInterval, Sense};

/// How an open edge is written.
pub(super) enum Split {
    /// As one `EDGE_CURVE`: its ends do not coincide.
    Whole,
    /// As two `EDGE_CURVE`s meeting at this point of its curve: its ends
    /// coincide within the linear tolerance, and one `EDGE_CURVE` between
    /// them would read as closed.
    At(Point3),
    /// As one `EDGE_CURVE` although its ends coincide: no point of its curve
    /// strictly between them was found.
    Unsplittable,
}

/// How `edge` is written. An error is a decode-context or resource failure
/// of the parameter search.
pub(super) fn midpoint(
    index: &ModelIndex<'_>,
    edge: &Edge,
    ctx: &DecodeContext<'_>,
) -> Result<Split, CodecError> {
    let Some(ends) = edge.ends.as_ref().filter(|ends| ends.start != ends.end) else {
        return Ok(Split::Whole);
    };
    let position = |id: &cadmpeg_ir::ids::VertexId| {
        let vertex = index.vertices(id.as_str(), StandardIndex)?;
        Some(
            index
                .points(vertex.point.as_str(), StandardIndex)?
                .position()
                .get(),
        )
    };
    let (Some(start), Some(end)) = (position(&ends.start), position(&ends.end)) else {
        return Ok(Split::Whole);
    };
    if !curve_endpoints_coincident([start, end], index.ir().tolerances.linear.get()) {
        return Ok(Split::Whole);
    }
    let Some(curve_id) = edge.curve() else {
        return Ok(Split::Whole);
    };
    let Some(curve) = index.curves(curve_id.as_str(), StandardIndex) else {
        return Ok(Split::Whole);
    };
    let stated = edge
        .param_range()
        .map(cadmpeg_ir::units::FiniteVector::get)
        .or(curve
            .parameter_range
            .map(IncreasingParameterInterval::endpoints));
    let range = if stated.is_some() {
        stated
    } else {
        let tolerance = index.ir().tolerances.linear.get();
        vertex_parameters(ctx, index, curve_id, [(start, tolerance), (end, tolerance)])?
            .and_then(|parameters| directed_range(parameters, model_curve_period(index, curve_id)))
            .filter(|(_, sense)| *sense == Sense::Forward)
            .map(|(range, _)| range)
    };
    let Some([first, last]) = range else {
        return Ok(Split::Unsplittable);
    };
    let middle = first * 0.5 + last * 0.5;
    if middle == first || middle == last {
        return Ok(Split::Unsplittable);
    }
    let point = finite_or_refusal(model_curve_point_by_id(
        EvaluationAdmission::Write(ctx),
        index,
        curve_id,
        middle,
    ))?;
    Ok(point.map_or(Split::Unsplittable, |point| Split::At(point.get())))
}
