// SPDX-License-Identifier: Apache-2.0
//! Wire bodies from 3D wire tessellations (`175`): one edge per polyline, with
//! the polyline as its curve.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_ir::brep::wire_body::WireBodyIds;
use cadmpeg_ir::geometry::sampled::{PolylineCurve, PolylineSamples};
use cadmpeg_ir::geometry::{Curve, CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::ids::{BodyId, CurveId, EdgeId, PointId, RegionId, ShellId, VertexId};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{FinitePoint3, ParameterInterval};
use cadmpeg_ir::topology::{Color, Edge, EdgeCarrier, EdgeEnds, Point, Vertex};
use cadmpeg_ir::CadIr;

use crate::loss::PrcLossCode;
use crate::model::tess::Tess3dWire;
use crate::read::tess::decode_wire_polylines;

use super::MeshError;

fn mint<T, E: std::fmt::Display>(
    mint: fn(String) -> Result<T, E>,
    kind: &str,
    key: &str,
) -> Result<T, MeshError> {
    mint(format!("prc:model:{kind}#{key}"))
        .map_err(|e| MeshError::Invalid(format!("{kind} identity: {e}")))
}

/// Adds the wire body of one tessellation, or nothing when no polyline has two
/// points.
pub(super) fn lower(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    tess: &Tess3dWire,
    unit_mm: f64,
    key: &str,
    owner: &str,
    losses: &mut Vec<LossNote>,
) -> Result<Option<BodyId>, MeshError> {
    let polylines = decode_wire_polylines(tess)?;
    let mut colors = polylines
        .iter()
        .flat_map(|p| p.point_colors.iter().chain(&p.segment_colors));
    let color = colors.next().copied();
    let one_color = colors.all(|&other| Some(other) == color);

    let mut edges = Vec::new();
    for (ordinal, polyline) in polylines.iter().enumerate() {
        let points = polyline
            .points
            .iter()
            .map(|p| {
                FinitePoint3::new(Point3::new(p[0] * unit_mm, p[1] * unit_mm, p[2] * unit_mm))
                    .ok_or_else(|| MeshError::Invalid("a wire point is not finite".into()))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let (Some(&first), Some(&last)) = (points.first(), points.last()) else {
            continue;
        };
        if points.len() < 2 {
            continue;
        }
        ctx.charge_entities(u64_from_index(points.len()), "PRC wire points")?;
        let segments = points
            .len()
            .checked_sub(1)
            .and_then(|segments| u32::try_from(segments).ok())
            .ok_or_else(|| MeshError::Invalid("too many wire points".into()))?;
        let range = ParameterInterval::new([0.0, f64::from(segments)])
            .map_err(|e| MeshError::Invalid(e.to_string()))?;
        let members = cadmpeg_ir::members::NonEmptyMembers::try_from(
            points.iter().map(|p| p.get()).collect::<Vec<_>>(),
        )
        .map_err(|_| MeshError::Invalid("an empty wire polyline".into()))?;
        let curve = PolylineCurve::new(PolylineSamples::Unparameterized { points: members }, 0.0)
            .map_err(|e| MeshError::Invalid(e.to_string()))?;

        let key = format!("{key}-{ordinal}");
        let mut vertex = |end: &str, position: FinitePoint3| -> Result<VertexId, MeshError> {
            let point = mint(PointId::mint, "point", &format!("{key}-{end}"))?;
            let id = mint(VertexId::mint, "vertex", &format!("{key}-{end}"))?;
            ir.geometry
                .points
                .push(Point::new(point.clone(), position, None));
            ir.geometry.vertices.push(Vertex::new(id.clone(), point));
            Ok(id)
        };
        let start = vertex("a", first)?;
        let end = if first == last {
            start.clone()
        } else {
            vertex("b", last)?
        };
        let curve_id = mint(CurveId::mint, "curve", &key)?;
        ir.geometry.curves.push(Curve::new(
            curve_id.clone(),
            CurveGeometry::Solved(SolvedCurveGeometry::Polyline(curve)),
        ));
        let edge_id = mint(EdgeId::mint, "edge", &key)?;
        let mut edge = Edge::new(edge_id.clone(), EdgeCarrier::Bounded(curve_id, range));
        edge.ends = Some(EdgeEnds::new(start, end));
        ir.geometry.edges.push(edge);
        edges.push(edge_id);
    }
    if edges.is_empty() {
        return Ok(None);
    }
    let ids = WireBodyIds {
        body: mint(BodyId::mint, "body", key)?,
        region: mint(RegionId::mint, "region", key)?,
        shell: mint(ShellId::mint, "shell", key)?,
    };
    let body_id = ids.body.clone();
    if let Some(body) = ir.geometry.push_wire_body(ids, edges, Vec::new()) {
        if let Some([r, g, b, a]) = color.filter(|_| one_color) {
            body.color = Some(Color::from_rgba8(r, g, b, a));
        }
    }
    if !one_color {
        losses.push(
            PrcLossCode::TessellationVertexColorsUnsupported.note(format!(
                "{owner}: a wire has several vertex colours, which a wire body cannot carry"
            )),
        );
    }
    Ok(Some(body_id))
}
