// SPDX-License-Identifier: Apache-2.0
//! Wire bodies restated as free curves and points. IGES has no entity for a
//! body without faces, but each of its curves is an entity of its own.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::write::without_faces_and_bodies;
use cadmpeg_ir::document::Topology;
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::geometry::{Curve, CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::ids::{CurveId, VertexId};
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::{
    Body, BodyKind, Edge, Face, IncreasingParameterInterval, Point, ShellMember,
};
use cadmpeg_ir::units::FiniteVector;
use cadmpeg_ir::CadIr;

use super::records::TopologyIndex;
use super::{
    close_point_with_tolerance, complete_regions, complete_shells, curve_reference_span, degrade,
    edge_span, finite_or_refusal, flatten_curve, is_decoder_free_geometry_body, ownership,
    point_position, same_range, solved_curve, topology_edge_explicit_tolerance, vertex_point_id,
};
use crate::loss::IgesLossCode;

/// The infix of the id of each curve that a restatement adds, between the id
/// of the curve it copies and its ordinal.
const RESTATED: &str = ":wire.";

/// What the wire bodies hold as free records.
#[derive(Default)]
struct FreeRecords<'ir> {
    /// The carrier of each edge, trimmed to the edge.
    curves: Vec<Curve>,
    /// The curves that a composite among `curves` lists, at any depth.
    constituents: Vec<&'ir Curve>,
    /// The range over which a composite runs each of them that is no composite.
    ranges: BTreeMap<CurveId, IncreasingParameterInterval>,
    /// The points of the vertices that bound no edge.
    points: Vec<&'ir Point>,
}

/// A document whose wire bodies are free records.
pub(super) struct Restated<'ir> {
    pub(super) document: Cow<'ir, CadIr>,
    /// The curves of wire edges, and the curves that those list, that only a
    /// record such as a construction still names. Copies of them state the edges.
    pub(super) kept: BTreeSet<CurveId>,
    pub(super) losses: Vec<LossNote>,
}

impl<'ir> Restated<'ir> {
    /// The document as it is.
    fn unchanged(ir: &'ir CadIr) -> Self {
        Self {
            document: Cow::Borrowed(ir),
            kept: BTreeSet::new(),
            losses: Vec::new(),
        }
    }
}

/// The document with each wire body restated as free curves, one for each edge
/// and trimmed to it, and free points, one for each vertex that bounds no
/// edge. Each body is charged `writer.wire-body-unjoined`, and each edge that
/// has no free curve `writer.free-geometry-omitted`. A body with an incomplete
/// or inconsistent hierarchy stays, and so does the free-geometry body of the
/// decoder. The transforms of the bodies are already placed.
pub(super) fn wire_bodies_as_free_records<'ir>(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    ir: &'ir CadIr,
) -> Result<Restated<'ir>, CodecError> {
    let wire = |body: &&Body| body.kind == BodyKind::Wire && !is_decoder_free_geometry_body(body);
    if !ir.geometry.bodies.iter().any(|body| wire(&body)) {
        return Ok(Restated::unchanged(ir));
    }
    let index = TopologyIndex::new(ir);
    let source = ownership::SourceOwnership::build(token, ir);
    let mut free = FreeRecords::default();
    let mut restated = BTreeSet::new();
    let mut losses = Vec::new();
    for body in ir.geometry.bodies.iter().filter(wire) {
        let Some(members) = members(&index, body) else {
            continue;
        };
        for member in members {
            match member {
                ShellMember::WireEdge { id } => {
                    let Some(edge) = index.edges.get(id.as_str()).copied() else {
                        continue;
                    };
                    let carrier = trimmed_carrier(ctx, &index, edge).and_then(|curve| {
                        collect_constituents(ctx, &index, &curve, &mut free)?;
                        Ok(curve)
                    });
                    match carrier {
                        Ok(mut curve) => {
                            // A dependent source entity is not free, but the
                            // curve of this edge is.
                            if source
                                .status(curve.source_object.as_ref())
                                .is_physically_dependent()
                            {
                                curve.source_object = None;
                            }
                            free.curves.push(curve);
                        }
                        Err(error) if degrade::ends_the_write(&error) => return Err(error),
                        Err(error) => {
                            losses.push(IgesLossCode::WriterFreeGeometryOmitted.note(format!(
                                "edge {id} of wire body {} was not written: {error}",
                                body.id
                            )));
                        }
                    }
                }
                ShellMember::FreeVertex { id } => {
                    let point = vertex_point_id(&index, id)?;
                    free.points
                        .extend(index.points.get(point.as_str()).copied());
                }
                ShellMember::Subd { .. } => {}
            }
        }
        losses.push(IgesLossCode::WriterWireBodyUnjoined.note(format!(
            "IGES defines no body without faces: each edge of wire body {} that is written is an \
             independent curve, and the file does not state which curves meet or belong together",
            body.id
        )));
        losses.extend(presentation_losses(body));
        restated.insert(body.id.as_str());
    }
    if restated.is_empty() {
        return Ok(Restated::unchanged(ir));
    }
    let mut document = ir.clone();
    document.geometry = without_bodies(ctx, ir, &restated)?;
    let kept = state(&mut document, free)?;
    losses.extend(removed_constructions(&ir.geometry, &document.geometry));
    Ok(Restated {
        document: Cow::Owned(document),
        kept,
        losses,
    })
}

/// The loss of the constructions, curves, and surfaces that `before` holds and
/// `after`, with the wire bodies restated, no longer does. A curve of an edge
/// that has no free curve is charged with the edge, and so are the curves that
/// it lists.
fn removed_constructions(before: &Topology, after: &Topology) -> Option<LossNote> {
    fn gone<'a>(
        before: impl Iterator<Item = &'a str>,
        after: impl Iterator<Item = &'a str>,
    ) -> usize {
        let after = after.collect::<BTreeSet<_>>();
        before.filter(|id| !after.contains(id)).count()
    }
    let curves = gone(
        before.procedural_curves.iter().map(|row| row.id.as_str()),
        after.procedural_curves.iter().map(|row| row.id.as_str()),
    );
    let by_id = before
        .curves
        .iter()
        .map(|row| (&row.id, row))
        .collect::<BTreeMap<_, _>>();
    let mut on_edges = BTreeSet::new();
    let mut pending = before
        .edges
        .iter()
        .filter_map(Edge::curve)
        .cloned()
        .collect::<Vec<_>>();
    while let Some(id) = pending.pop() {
        if let Some(curve) = by_id.get(&id) {
            if on_edges.insert(id) {
                pending.extend(listed(curve));
            }
        }
    }
    let supports = gone(
        before
            .curves
            .iter()
            .filter(|row| !on_edges.contains(&row.id))
            .map(|row| row.id.as_str()),
        after.curves.iter().map(|row| row.id.as_str()),
    );
    let surfaces = gone(
        before.surfaces.iter().map(|row| row.id.as_str()),
        after.surfaces.iter().map(|row| row.id.as_str()),
    );
    (curves != 0 || supports != 0 || surfaces != 0).then(|| {
        IgesLossCode::ProceduralReduced.note(format!(
            "{curves} procedural curve definition(s) of wire bodies, and {supports} curve(s) and \
             {surfaces} surface(s) that nothing else uses, were not written: an edge states the \
             solved form of its curve"
        ))
    })
}

/// The geometry of `ir` without the bodies `restated` and the records that
/// only they use. A record outside the geometry that names one of these holds
/// none of them: such a curve would be written beside the one that restates
/// it.
fn without_bodies(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    restated: &BTreeSet<&str>,
) -> Result<Topology, CodecError> {
    let mut geometry_only = CadIr::empty();
    geometry_only.geometry = ir.geometry.clone();
    Ok(
        without_faces_and_bodies(ctx, &geometry_only, &BTreeSet::new(), restated, &mut None)?
            .geometry,
    )
}

/// The members of the shells of `body`, or `None` where its hierarchy is
/// incomplete or names a record that the document does not hold, or where a
/// face belongs to one of the shells.
fn members<'ir>(index: &TopologyIndex<'ir>, body: &Body) -> Option<Vec<&'ir ShellMember>> {
    let mut members = Vec::new();
    let mut edges = BTreeSet::new();
    let placed = |vertex: &VertexId| {
        vertex_point_id(index, vertex).is_ok_and(|point| index.points.contains_key(point.as_str()))
    };
    let regions = complete_regions(index.ir, &body.id).ok()?;
    if regions.is_empty() {
        return None;
    }
    for region in regions {
        let shells = complete_shells(index.ir, region).ok()?;
        if shells.is_empty() {
            return None;
        }
        for shell in shells {
            let shell = index.shells.get(shell.as_str()).copied()?;
            let holds_face = |face: &Face| face.shell == shell.id;
            if shell.region != region.id || index.ir.geometry.faces.iter().any(holds_face) {
                return None;
            }
            for member in &shell.members {
                let stated = match member {
                    ShellMember::WireEdge { id } => {
                        edges.insert(id)
                            && index
                                .edges
                                .get(id.as_str())
                                .is_some_and(|edge| edge.vertices().all(placed))
                    }
                    ShellMember::FreeVertex { id } => placed(id),
                    ShellMember::Subd { .. } => false,
                };
                if !stated {
                    return None;
                }
                members.push(member);
            }
        }
    }
    Some(members)
}

/// The carrier of `edge` over the range of the edge.
fn trimmed_carrier(
    ctx: &DecodeContext<'_>,
    index: &TopologyIndex<'_>,
    edge: &Edge,
) -> Result<Curve, CodecError> {
    let id = edge
        .curve()
        .ok_or_else(|| CodecError::NotImplemented(format!("edge {} states no curve", edge.id)))?;
    let curve = index.curves.get(id.as_str()).copied().ok_or_else(|| {
        CodecError::malformed(format_args!(
            "IGES edge {} references missing curve {id}",
            edge.id
        ))
    })?;
    let solved = solved_curve(curve)?;
    let geometry = flatten_curve(solved)?;
    let range = if edge.ends.is_some() {
        edge_span(ctx, index, edge, &geometry)?.range
    } else {
        let whole = geometry
            .solved()
            .and_then(SolvedCurveGeometry::closed_traversal_range)
            .and_then(|range| FiniteVector::new(range.endpoints()))
            .ok_or_else(|| {
                CodecError::NotImplemented(format!(
                    "edge {} has no vertex and its curve is not closed",
                    edge.id
                ))
            })?;
        if edge.param_range().is_some_and(|range| {
            !same_range([0.0, range[1] - range[0]], [0.0, whole[1] - whole[0]])
        }) {
            return Err(CodecError::NotImplemented(format!(
                "edge {} has no vertex and covers a part of its curve",
                edge.id
            )));
        }
        whole
    };
    let mut trimmed = curve.clone();
    // A composite states the interval that its pieces lie in, not a trim, and
    // `edge_span` admits an edge only over all of them.
    if !matches!(
        geometry,
        CurveGeometry::Solved(SolvedCurveGeometry::Composite { .. })
    ) {
        if let Some(ends) = &edge.ends {
            let tolerance = topology_edge_explicit_tolerance(index, edge);
            for (vertex, parameter) in [(&ends.start, range[0]), (&ends.end, range[1])] {
                let stated = point_position(index, &vertex_point_id(index, vertex)?)?.get();
                let reached = finite_or_refusal(cadmpeg_ir::eval::decode::curve_point(
                    EvaluationAdmission::Write(ctx),
                    &geometry,
                    parameter,
                ))?;
                if reached
                    .is_none_or(|point| !close_point_with_tolerance(point.get(), stated, tolerance))
                {
                    return Err(CodecError::malformed(format_args!(
                        "IGES edge {} endpoints disagree with its curve parameter range",
                        edge.id
                    )));
                }
            }
        }
        trimmed.parameter_range = Some(
            IncreasingParameterInterval::from_finite_endpoints(range).ok_or_else(|| {
                CodecError::malformed(format_args!(
                    "IGES edge {} requires a finite non-zero parameter span",
                    edge.id
                ))
            })?,
        );
    }
    Ok(trimmed)
}

/// Adds to `free` the curves that `curve` lists as a composite, at any depth,
/// each with the range over which the composite runs it. An edge on such a
/// curve states that range, and leaves with its body.
fn collect_constituents<'ir>(
    ctx: &DecodeContext<'_>,
    index: &TopologyIndex<'ir>,
    curve: &Curve,
    free: &mut FreeRecords<'ir>,
) -> Result<(), CodecError> {
    let mut found = BTreeSet::new();
    let mut constituents = Vec::new();
    let mut ranges = BTreeMap::new();
    let mut pending = listed(curve);
    while let Some(id) = pending.pop() {
        if !found.insert(id.clone()) {
            continue;
        }
        let Some(child) = index.curves.get(id.as_str()).copied() else {
            continue;
        };
        constituents.push(child);
        let further = listed(child);
        if further.is_empty() {
            let geometry = flatten_curve(solved_curve(child)?)?;
            let range = curve_reference_span(ctx, index.ir, &id, &geometry)?.range;
            let range =
                IncreasingParameterInterval::from_finite_endpoints(range).ok_or_else(|| {
                    CodecError::malformed(format_args!(
                        "IGES composite child curve {id} requires a finite non-zero parameter span"
                    ))
                })?;
            ranges.insert(id, range);
        }
        pending.extend(further);
    }
    free.constituents.append(&mut constituents);
    free.ranges.append(&mut ranges);
    Ok(())
}

/// The curves that `curve` lists as a composite.
pub(super) fn listed(curve: &Curve) -> Vec<CurveId> {
    match curve.geometry.solved().map(SolvedCurveGeometry::unplaced) {
        Some(SolvedCurveGeometry::Composite { segments, .. }) => segments
            .iter()
            .map(|segment| segment.curve.clone())
            .collect(),
        _ => Vec::new(),
    }
}

/// An id for a copy of the record `stated`: the same one where `held` has none
/// with it, and a new one otherwise. Adds it to `held`.
fn free_id<T>(held: &mut BTreeSet<T>, stated: &T) -> Result<T, CodecError>
where
    T: Clone + Ord + std::fmt::Display + TryFrom<String>,
    T::Error: std::fmt::Display,
{
    let mut id = stated.clone();
    let mut ordinal = 0_usize;
    while !held.insert(id.clone()) {
        ordinal += 1;
        id = T::try_from(format!("{stated}{RESTATED}{ordinal}")).map_err(CodecError::malformed)?;
    }
    Ok(id)
}

/// Adds `free` to `document`, and returns the ids of the restated curves that
/// the document still holds for a record other than an edge or a free curve.
/// A curve that a free composite lists is stated by that composite, and on its
/// own where the composite is not written. A curve or point
/// keeps its id where the document no longer holds one with it, and takes a new
/// one otherwise, so a record that stays keeps the curve it names. A free curve
/// states its solved form, because its construction leaves with its body.
fn state(document: &mut CadIr, free: FreeRecords<'_>) -> Result<BTreeSet<CurveId>, CodecError> {
    let geometry = &mut document.geometry;
    let mut curves = geometry
        .curves
        .iter()
        .map(|curve| curve.id.clone())
        .collect::<BTreeSet<_>>();
    let on_edges = geometry
        .edges
        .iter()
        .filter_map(Edge::curve)
        .collect::<BTreeSet<_>>();
    let constituents = free
        .constituents
        .into_iter()
        .map(|child| (&child.id, child))
        .collect::<BTreeMap<_, _>>();
    let mut kept = free
        .curves
        .iter()
        .map(|curve| &curve.id)
        .chain(constituents.keys().copied())
        .filter(|id| curves.contains(*id) && !on_edges.contains(id))
        .cloned()
        .collect::<BTreeSet<_>>();
    let by_id = geometry
        .curves
        .iter()
        .map(|curve| (&curve.id, curve))
        .collect::<BTreeMap<_, _>>();
    let mut pending = geometry
        .curves
        .iter()
        .filter(|curve| !kept.contains(&curve.id))
        .flat_map(listed)
        .collect::<Vec<_>>();
    while let Some(id) = pending.pop() {
        if kept.remove(&id) {
            pending.extend(by_id.get(&id).copied().map(listed).unwrap_or_default());
        }
    }
    let mut renamed = BTreeMap::new();
    for id in constituents.keys().copied() {
        renamed.insert(id.clone(), free_id(&mut curves, id)?);
    }
    let restated = |curve: &mut Curve| {
        if let Some(solved) = curve.geometry.solved().cloned() {
            curve.geometry = CurveGeometry::Solved(solved);
        }
        if let CurveGeometry::Solved(SolvedCurveGeometry::Composite { segments, .. }) =
            &mut curve.geometry
        {
            for segment in segments.iter_mut() {
                if let Some(id) = renamed.get(&segment.curve) {
                    segment.curve.clone_from(id);
                }
            }
        }
    };
    for (id, child) in &constituents {
        let mut child = (*child).clone();
        restated(&mut child);
        if let Some(range) = free.ranges.get(*id) {
            child.parameter_range = Some(*range);
        }
        if let Some(id) = renamed.get(*id) {
            child.id.clone_from(id);
        }
        geometry.curves.push(child);
    }
    for mut curve in free.curves {
        restated(&mut curve);
        curve.id = free_id(&mut curves, &curve.id)?;
        geometry.curves.push(curve);
    }
    let mut points = geometry
        .points
        .iter()
        .map(|point| point.id.clone())
        .collect::<BTreeSet<_>>();
    for point in free.points {
        let id = free_id(&mut points, &point.id)?;
        geometry.points.push(Point::new(id, point.position(), None));
    }
    Ok(kept)
}

/// The name, color, and visibility of `body`, which no entity can state.
fn presentation_losses(body: &Body) -> impl Iterator<Item = LossNote> + '_ {
    [
        (
            body.name.is_some(),
            IgesLossCode::WriterBodyNameNotRepresented,
            "name",
        ),
        (
            body.color.is_some(),
            IgesLossCode::WriterBodyColorNotRepresented,
            "color",
        ),
        (
            body.visible.is_some(),
            IgesLossCode::WriterBodyVisibilityNotRepresented,
            "visibility",
        ),
    ]
    .into_iter()
    .filter(|(stated, _, _)| *stated)
    .map(|(_, code, field)| {
        code.note(format!(
            "IGES wire body {} has no owning Directory Entry for its {field}",
            body.id
        ))
    })
}

#[cfg(test)]
mod tests {
    use super::{members, BodyKind, TopologyIndex};

    #[test]
    fn a_wire_body_with_a_face_is_not_restated() {
        let mut ir = cadmpeg_ir::examples::unit_cube().expect("the cube");
        ir.geometry.bodies[0].kind = BodyKind::Wire;
        assert!(members(&TopologyIndex::new(&ir), &ir.geometry.bodies[0]).is_none());

        ir.geometry.faces.clear();
        assert!(members(&TopologyIndex::new(&ir), &ir.geometry.bodies[0]).is_some());
    }
}
