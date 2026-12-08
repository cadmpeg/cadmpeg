// SPDX-License-Identifier: Apache-2.0
//! Admit straight edge endpoint bounds and cache-first spring support relations.

use crate::loss::F3dLossCode;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::curve_payloads::SpringCurvePayload;
use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
use cadmpeg_ir::geometry::surface_curves::SpringLayout;
use cadmpeg_ir::index::ModelIndex;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::CadIr;
use std::collections::HashMap;

/// What the admission of one record leaves unstated.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Note {
    /// A support side of the procedural curve `curve` keeps its native
    /// support fields without a neutral surface chart.
    SupportChart {
        curve: String,
        side: usize,
    },
    /// The spring curve `curve` keeps native support pcurves whose endpoint
    /// relation is unresolved.
    SpringPcurve {
        curve: String,
    },
    LineEndpointOffCarrier {
        edge: String,
        end: usize,
    },
}

impl Note {
    /// The record the note names.
    pub(crate) fn record(&self) -> &str {
        match self {
            Self::LineEndpointOffCarrier { edge, .. } => edge,
            Self::SupportChart { curve, .. } | Self::SpringPcurve { curve } => curve,
        }
    }

    /// The loss of the note for the record whose key is `key`.
    pub(crate) fn loss(&self, key: &str) -> LossNote {
        match self {
            Self::LineEndpointOffCarrier { end, .. } => F3dLossCode::LineEndpointOffCarrier.note(format!("Edge {key} endpoint {end} is off its line carrier; its stored parameter is retained")),
            Self::SupportChart { side, .. } => F3dLossCode::ProceduralSupportChartUnresolved.note(
                format!("Curve {key} support side {side} retains its native support fields without a neutral surface chart"),
            ),
            Self::SpringPcurve { .. } => F3dLossCode::SpringSupportPcurveUnresolved.note(format!(
                "Curve {key} retains native support pcurves whose endpoint relation is unresolved"
            )),
        }
    }
}

/// Admits the geometry of `ir`, and pushes to `losses` one loss per note.
pub(super) fn admit(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<usize, CodecError> {
    let mut notes = Vec::new();
    let projected = admit_noted(ctx, ir, &mut notes)?;
    losses.extend(notes.iter().map(|note| note.loss(note.record())));
    Ok(projected)
}

/// Admits the geometry of `ir`, and pushes to `notes` what the admission of
/// each record leaves unstated.
pub(crate) fn admit_noted(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    notes: &mut Vec<Note>,
) -> Result<usize, CodecError> {
    let projected = project_line_endpoints(ir, notes)?;
    for curve in &ir.geometry.procedural_curves {
        let context = match curve.definition() {
            ProceduralCurveDefinition::Intersection { context, .. } => context,
            ProceduralCurveDefinition::SurfaceCurve { family, .. } => family.context(),
            ProceduralCurveDefinition::SurfaceOffset(offset) => offset.context(),
            ProceduralCurveDefinition::Deformable(deformable) => deformable.context(),
            ProceduralCurveDefinition::Spring(spring) => spring.support_context(),
            _ => continue,
        };
        for (side, support) in context.sides().iter().enumerate() {
            if support.surface.is_none() && support.pcurve.is_some() {
                notes.push(Note::SupportChart {
                    curve: curve.id.as_str().to_owned(),
                    side,
                });
            }
        }
    }

    if !ir.geometry.procedural_curves.iter().any(|curve| {
        matches!(curve.definition(), ProceduralCurveDefinition::Spring(spring)
            if matches!(spring.layout(), SpringLayout::CacheFirst { .. }))
    }) {
        return Ok(projected);
    }
    let index = ModelIndex::new_model_only(ir);
    let mut owners = HashMap::new();
    for curve in &ir.geometry.curves {
        if let Some(construction) = curve.geometry.procedural_construction() {
            owners
                .entry(construction)
                .and_modify(|owner| *owner = None)
                .or_insert(Some(curve));
        }
    }
    let mut replacements = Vec::new();
    for (slot, curve) in ir.geometry.procedural_curves.iter().enumerate() {
        let ProceduralCurveDefinition::Spring(spring) = curve.definition() else {
            continue;
        };
        if !matches!(spring.layout(), SpringLayout::CacheFirst { .. }) {
            continue;
        }
        let Some(owner) = owners.get(&curve.id).copied().flatten() else {
            continue;
        };
        let sides = cadmpeg_ir::validate::geometry_consistency::cache_support_endpoint_failures(
            ctx,
            &index,
            owner,
            spring.support_context(),
            curve
                .cache_fit_tolerance()
                .map(cadmpeg_ir::geometry::legacy_cache::FitTolerance::get),
        )?;
        if sides.is_empty() {
            continue;
        }
        let mut layout = spring.layout().to_raw();
        let SpringLayout::CacheFirst { context, .. } = &mut layout else {
            continue;
        };
        for side in sides {
            context.set_unmapped_pcurve(side, None);
        }
        let replacement = SpringCurvePayload::try_new(layout, *spring.direction())
            .map_err(CodecError::malformed)?;
        replacements.push((slot, replacement));
    }
    for (slot, replacement) in replacements {
        let curve = &mut ir.geometry.procedural_curves[slot];
        curve.replace_definition(ProceduralCurveDefinition::Spring(replacement));
        notes.push(Note::SpringPcurve {
            curve: curve.id.as_str().to_owned(),
        });
    }
    Ok(projected)
}

#[cfg(test)]
mod tests;

pub(crate) fn project_line_endpoints(
    ir: &mut CadIr,
    notes: &mut Vec<Note>,
) -> Result<usize, CodecError> {
    use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
    use cadmpeg_ir::math::Point3;
    use cadmpeg_ir::scalar::PositiveLength;
    let curves = ir
        .geometry
        .curves
        .iter()
        .filter_map(|curve| match &curve.geometry {
            CurveGeometry::Solved(SolvedCurveGeometry::Line(line)) => {
                Some((curve.id.as_str(), line))
            }
            _ => None,
        })
        .collect::<HashMap<_, _>>();
    let vertices = ir
        .geometry
        .vertices
        .iter()
        .map(|vertex| (vertex.id.as_str(), vertex))
        .collect::<HashMap<_, _>>();
    let points = ir
        .geometry
        .points
        .iter()
        .map(|point| (point.id.as_str(), point.position().get()))
        .collect::<HashMap<_, _>>();
    let mut projected = 0;
    for edge in &mut ir.geometry.edges {
        let (Some(line), Some(range), Some(ends)) = (
            edge.curve().and_then(|id| curves.get(id.as_str())),
            edge.param_range(),
            edge.ends.as_ref(),
        ) else {
            continue;
        };
        let origin = line.origin().get();
        let d = *line.direction().as_raw();
        let at = |t: f64| Point3::new(origin.x + t * d.x, origin.y + t * d.y, origin.z + t * d.z);
        let mut parameters = range.get();
        for (end, id) in [&ends.start, &ends.end].into_iter().enumerate() {
            let Some(vertex) = vertices.get(id.as_str()) else {
                continue;
            };
            let Some(point) = points.get(vertex.point.as_str()) else {
                continue;
            };
            let linear = ir.tolerances.linear.get();
            let tolerance = edge
                .tolerance
                .map_or(linear, PositiveLength::get)
                .max(vertex.tolerance.map_or(linear, PositiveLength::get));
            if point.distance(at(parameters[end])) <= tolerance {
                continue;
            }
            let t = (point.x - origin.x) * d.x
                + (point.y - origin.y) * d.y
                + (point.z - origin.z) * d.z;
            if !t.is_finite() || point.distance(at(t)) > tolerance {
                notes.push(Note::LineEndpointOffCarrier {
                    edge: edge.id.as_str().to_owned(),
                    end,
                });
                continue;
            }
            parameters[end] = t;
            projected += 1;
        }
        edge.carrier =
            cadmpeg_ir::topology::EdgeCarrier::new(edge.curve().cloned(), Some(parameters))
                .map_err(CodecError::malformed)?;
    }
    Ok(projected)
}

pub(crate) fn record_projected(coverage: &mut cadmpeg_ir::report::decode::Coverage, count: usize) {
    if count != 0 {
        let key =
            cadmpeg_ir::report::decode::CoverageKey::new("geometry.line-edge-endpoints-projected");
        let total = coverage.get(key.as_str()).copied().unwrap_or(0) + count;
        coverage.record(key, total);
    }
}
