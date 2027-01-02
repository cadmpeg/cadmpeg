// SPDX-License-Identifier: Apache-2.0
//! Neutral topology of one native body.
//!
//! One neutral record is written per native record, keyed by the model
//! body's persistent key and the record's index. Native loops are stored
//! about their surface's natural normal; a face that its shell uses
//! reversed has each loop written backwards, so every neutral loop runs
//! counterclockwise about the face's oriented normal. Each coedge's radial
//! partner is the next use in its edge's radial order.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, HashMap, HashSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::annotations::AnnotationBuilder;
use cadmpeg_ir::brep::Topology;
use cadmpeg_ir::geometry::pcurve::{Pcurve, PcurveMetadata};
use cadmpeg_ir::geometry::{Curve, CurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry};
use cadmpeg_ir::identity_hash::FastBuildHasher;
use cadmpeg_ir::ids::{
    BodyId, CoedgeId, CurveId, EdgeId, FaceId, IdentityKey, LoopId, PcurveId, PointId, RegionId,
    ShellId, SurfaceId, VertexId,
};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::DirectedParameterRange;
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::scalar::ParameterInterval;
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::topology::edge_balance::{body_kind, kind_of_closed_parts};
use cadmpeg_ir::topology::{
    Body, BodyKind, Coedge, Edge, EdgeCarrier, EdgeEnds, Face, FaceLoops, Loop, LoopBoundary,
    LoopRing, PcurveUse, Point, Region, Sense, Shell, ShellMember, Vertex,
};
use cadmpeg_ir::Exactness;

use super::brep::{Brep, Loop as NativeLoop, Shell as NativeShell, Surface as NativeSurface};
use super::carrier::{self, Transfer};
use crate::loss::SolidcraftLossCode;

#[derive(Debug, Default)]
pub(super) struct Tally {
    counts: BTreeMap<SolidcraftLossCode, Option<usize>>,
}

impl Tally {
    fn add(&mut self, code: SolidcraftLossCode, count: usize) {
        if count > 0 {
            self.counts
                .entry(code)
                .and_modify(|slot| *slot = slot.and_then(|current| current.checked_add(count)))
                .or_insert(Some(count));
        }
    }

    pub(super) fn merge(&mut self, other: Self) {
        for (code, count) in other.counts {
            match count {
                Some(count) => self.add(code, count),
                None => {
                    self.counts.insert(code, None);
                }
            }
        }
    }

    pub(super) fn notes(self) -> Vec<LossNote> {
        self.counts
            .into_iter()
            .map(|(code, count)| {
                let count = match count {
                    Some(count) => count.to_string(),
                    None => "more than usize::MAX".to_owned(),
                };
                code.note(match code {
                    SolidcraftLossCode::CurveUntyped => format!(
                        "{count} cached edges have a curve with no neutral carrier and are \
                         written without one"
                    ),
                    SolidcraftLossCode::CurveApproximated => format!(
                        "{count} cached surface-intersection edges take their leader curve as \
                         their carrier"
                    ),
                    SolidcraftLossCode::SurfaceUntyped => {
                        format!("{count} cached faces have a surface with no neutral carrier")
                    }
                    SolidcraftLossCode::PcurveOmitted => format!(
                        "{count} cached pcurves are in the parameters of a NURBS form that the \
                         neutral carrier does not use, and are omitted"
                    ),
                    SolidcraftLossCode::BlendReduced => format!(
                        "{count} cached blend faces keep their net as their carrier; the blend \
                         definitions stay in the retained cache"
                    ),
                    SolidcraftLossCode::SweepReduced => format!(
                        "{count} cached sweep faces keep their net as their carrier; the sweep \
                         definitions stay in the retained cache"
                    ),
                    SolidcraftLossCode::BallPatchReduced => format!(
                        "{count} cached ball patch faces keep their net as their carrier; the \
                         spheres stay in the retained cache"
                    ),
                    SolidcraftLossCode::RevolutionReduced => format!(
                        "{count} cached placed revolution faces keep their net as their carrier; \
                         the revolution definitions stay in the retained cache"
                    ),
                    SolidcraftLossCode::FaceShared => format!(
                        "{count} cached faces are used by two shells and are written in the \
                         first one only"
                    ),
                    SolidcraftLossCode::EdgeRingInvalid => format!(
                        "{count} cached edges state an invalid or incomplete radial ring and are \
                         linked in coedge order"
                    ),
                    _ => format!("{count} cached records"),
                })
            })
            .collect()
    }
}

pub(super) struct Sink<'s> {
    pub(super) geometry: &'s mut Topology,
    pub(super) annotations: &'s mut AnnotationBuilder,
    pub(super) tally: &'s mut Tally,
}

struct Ids<'k> {
    scope: &'k IdentityKey,
}

macro_rules! minter {
    ($name:ident, $ty:ty, $kind:literal) => {
        fn $name(&self, key: impl Into<IdentityKey>) -> $ty {
            <$ty>::compose(
                &cadmpeg_ir::identity_namespace!("solidcraft", "cache", $kind),
                self.scope.clone().colon(key),
            )
        }
    };
}

impl Ids<'_> {
    minter!(surface, SurfaceId, "surface");
    minter!(face, FaceId, "face");
    minter!(loop_, LoopId, "loop");
    minter!(coedge_key, CoedgeId, "coedge");
    minter!(edge, EdgeId, "edge");
    minter!(curve, CurveId, "curve");
    minter!(pcurve_key, PcurveId, "pcurve");
    minter!(vertex, VertexId, "vertex");
    minter!(point, PointId, "point");
    minter!(shell, ShellId, "shell");
    minter!(region, RegionId, "region");

    fn body(&self) -> BodyId {
        BodyId::compose(
            &cadmpeg_ir::identity_namespace!("solidcraft", "cache", "body"),
            self.scope.clone(),
        )
    }

    fn use_key(face: usize, loop_: usize, position: usize) -> IdentityKey {
        IdentityKey::from(face).colon(loop_).colon(position)
    }

    fn loop_id(&self, face: usize, loop_: usize) -> LoopId {
        self.loop_(IdentityKey::from(face).colon(loop_))
    }

    fn coedge(&self, face: usize, loop_: usize, position: usize) -> CoedgeId {
        self.coedge_key(Self::use_key(face, loop_, position))
    }

    fn pcurve(&self, face: usize, loop_: usize, position: usize) -> PcurveId {
        self.pcurve_key(Self::use_key(face, loop_, position))
    }

    fn pcurve_piece(&self, face: usize, loop_: usize, position: usize, piece: usize) -> PcurveId {
        if piece == 0 {
            self.pcurve(face, loop_, position)
        } else {
            self.pcurve_key(Self::use_key(face, loop_, position).colon(piece))
        }
    }
}

fn index(value: u32, length: usize, what: &str) -> Result<usize, CodecError> {
    usize::try_from(value)
        .ok()
        .filter(|index| *index < length)
        .ok_or_else(|| {
            CodecError::malformed(format_args!(
                "cached body {what} index {value} is out of range"
            ))
        })
}

fn tolerance(value: f64) -> Option<PositiveLength> {
    PositiveLength::new(value)
}

type UseKey = (usize, usize, usize);

pub(super) fn emit(
    ctx: &DecodeContext<'_>,
    brep: &Brep,
    scope: &IdentityKey,
    name: Option<String>,
    sink: &mut Sink<'_>,
) -> Result<Option<BodyId>, CodecError> {
    let ids = Ids { scope };
    let records = [
        brep.vertices.len(),
        brep.edges.len(),
        brep.faces.len(),
        brep.shells.len(),
        brep.regions.len(),
    ]
    .into_iter()
    .try_fold(0_u64, |acc, len| {
        acc.checked_add(cadmpeg_core::decode::u64_from_index(len))
    })
    .ok_or_else(|| CodecError::malformed("solidcraft cached body record count overflow"))?;
    ctx.charge_entities(records, "solidcraft cached body")?;
    if brep.shells.is_empty() {
        return Ok(None);
    }

    let mut owner: Vec<Option<usize>> = vec![None; brep.shells.len()];
    for (region, record) in brep.regions.iter().enumerate().skip(1) {
        if record.void {
            continue;
        }
        for shell in &record.shells {
            let shell = index(*shell, brep.shells.len(), "shell")?;
            owner[shell].get_or_insert(region);
        }
    }
    let owner: Vec<usize> = owner
        .into_iter()
        .map(|region| region.unwrap_or(0))
        .collect();

    let mut face_use: Vec<Option<(usize, bool)>> = vec![None; brep.faces.len()];
    let mut shared = 0_usize;
    for (shell, record) in brep.shells.iter().enumerate() {
        if let NativeShell::Faces { faces, .. } = record {
            for oriented in faces {
                let face = index(oriented.face, brep.faces.len(), "face")?;
                match face_use[face] {
                    None => face_use[face] = Some((shell, oriented.forward)),
                    Some(_) => {
                        shared = shared.checked_add(1).ok_or_else(|| {
                            CodecError::malformed("solidcraft shared face count overflow")
                        })?;
                    }
                }
            }
        }
    }
    sink.tally.add(SolidcraftLossCode::FaceShared, shared);

    let mut stated_rings: Vec<(EdgeId, Vec<UseKey>)> = Vec::new();
    let mut invalid_rings = 0usize;
    for (edge, record) in brep.edges.iter().enumerate() {
        if record.uses.is_empty() {
            continue;
        }
        let mut uses: Vec<UseKey> = Vec::with_capacity(record.uses.len());
        let mut seen: HashSet<UseKey, FastBuildHasher> =
            HashSet::with_capacity_and_hasher(record.uses.len(), FastBuildHasher::default());
        let mut valid = true;
        for edge_use in &record.uses {
            let Ok(face) = index(edge_use.face, brep.faces.len(), "face") else {
                valid = false;
                break;
            };
            let Ok(loop_) = usize::try_from(edge_use.loop_) else {
                valid = false;
                break;
            };
            let Ok(pos) = usize::try_from(edge_use.position) else {
                valid = false;
                break;
            };
            let matches_edge = matches!(
                brep.faces[face].loops.get(loop_),
                Some(NativeLoop::Edges { edges })
                    if edges.get(pos).is_some_and(|oe| usize::try_from(oe.edge).ok() == Some(edge))
            );
            let key = (face, loop_, pos);
            if !matches_edge || !seen.insert(key) {
                valid = false;
                break;
            }
            uses.push(key);
        }
        if !valid {
            invalid_rings = invalid_rings
                .checked_add(1)
                .ok_or_else(|| CodecError::malformed("solidcraft invalid ring count overflow"))?;
        } else if uses.len() > 1 {
            stated_rings.push((ids.edge(edge), uses));
        }
    }

    let mut positions = Vec::with_capacity(brep.vertices.len());
    for (vertex, record) in brep.vertices.iter().enumerate() {
        let position = FinitePoint3::new(Point3::new(
            record.point[0],
            record.point[1],
            record.point[2],
        ))
        .ok_or_else(|| CodecError::malformed("cached vertex is not finite"))?;
        sink.geometry
            .points
            .push(Point::new(ids.point(vertex), position, None));
        sink.geometry.vertices.push(Vertex {
            tolerance: tolerance(record.tolerance),
            ..Vertex::new(ids.vertex(vertex), ids.point(vertex))
        });
        positions.push(record.point);
    }

    let mut untyped_curves = 0_usize;
    let mut approximated = 0_usize;
    let mut edge_carriers: Vec<Option<(usize, [f64; 2])>> = Vec::with_capacity(brep.edges.len());
    for (edge, record) in brep.edges.iter().enumerate() {
        let start = index(record.vertices[0], positions.len(), "vertex")?;
        let end = index(record.vertices[1], positions.len(), "vertex")?;
        let carrier =
            match carrier::edge_carrier(record, [positions[start], positions[end]], start == end) {
                Ok(found) => {
                    let curve = ids.curve(edge);
                    let curve_index = sink.geometry.curves.len();
                    sink.geometry.curves.push(Curve::new(
                        curve.clone(),
                        CurveGeometry::Solved(found.geometry),
                    ));
                    sink.annotations.exactness(&curve, Exactness::Derived);
                    if found.approximated {
                        approximated = approximated.checked_add(1).ok_or_else(|| {
                            CodecError::malformed("solidcraft approximated curve count overflow")
                        })?;
                    }
                    match ParameterInterval::new(found.interval) {
                        Ok(interval) => {
                            edge_carriers.push(Some((curve_index, found.interval)));
                            EdgeCarrier::Bounded(curve, interval)
                        }
                        Err(_) => {
                            edge_carriers.push(None);
                            EdgeCarrier::Curve(curve)
                        }
                    }
                }
                Err(_) => {
                    untyped_curves = untyped_curves.checked_add(1).ok_or_else(|| {
                        CodecError::malformed("solidcraft untyped curve count overflow")
                    })?;
                    edge_carriers.push(None);
                    EdgeCarrier::Free
                }
            };
        sink.geometry.edges.push(Edge {
            ends: Some(EdgeEnds::new(ids.vertex(start), ids.vertex(end))),
            tolerance: tolerance(record.tolerance),
            ..Edge::new(ids.edge(edge), carrier)
        });
    }
    sink.tally
        .add(SolidcraftLossCode::CurveUntyped, untyped_curves);
    sink.tally
        .add(SolidcraftLossCode::CurveApproximated, approximated);

    let coedge_start = sink.geometry.coedges.len();
    let mut untyped_surfaces = 0_usize;
    let mut omitted = 0_usize;
    for (face, record) in brep.faces.iter().enumerate() {
        let Some((shell, forward)) = face_use[face] else {
            return Err(CodecError::malformed(format_args!(
                "cached face {face} is in no shell"
            )));
        };
        let (geometry, transfer, agrees) = match carrier::face_carrier(record) {
            Ok(found) => {
                if let Some(code) = found.reduced {
                    sink.tally.add(code, 1);
                }
                (found.geometry, found.transfer, found.agrees)
            }
            Err(_) => {
                untyped_surfaces = untyped_surfaces.checked_add(1).ok_or_else(|| {
                    CodecError::malformed("solidcraft untyped surface count overflow")
                })?;
                (
                    SolvedSurfaceGeometry::Unknown { record: None },
                    Transfer::Omit,
                    true,
                )
            }
        };
        let surface = ids.surface(face);
        let surface_index = sink.geometry.surfaces.len();
        sink.geometry.surfaces.push(Surface::new(
            surface.clone(),
            SurfaceGeometry::Solved(geometry),
        ));
        sink.annotations.exactness(&surface, Exactness::Derived);
        let face_id = ids.face(face);
        let reversed = !forward;
        let mut loops = Vec::with_capacity(record.loops.len());
        for (loop_index, native) in record.loops.iter().enumerate() {
            let loop_id = ids.loop_id(face, loop_index);
            let boundary = match native {
                NativeLoop::Vertex { vertex } => LoopBoundary::Vertex {
                    vertex: ids.vertex(index(*vertex, positions.len(), "vertex")?),
                    pcurves: Vec::new(),
                },
                NativeLoop::Edges { edges } => {
                    let order: Vec<usize> = if reversed {
                        (0..edges.len()).rev().collect()
                    } else {
                        (0..edges.len()).collect()
                    };
                    let mut ring = Vec::with_capacity(edges.len());
                    for position in order {
                        let oriented = &edges[position];
                        let edge = index(oriented.edge, brep.edges.len(), "edge")?;
                        let runs = oriented.forward != reversed;
                        let coedge = ids.coedge(face, loop_index, position);
                        let mut pcurves = Vec::new();
                        match transfer {
                            Transfer::Map(map, offset) => {
                                match carrier::pcurve(&oriented.pcurve, map, offset) {
                                    Ok(pcurve_geometry) => {
                                        let pcurve = ids.pcurve(face, loop_index, position);
                                        sink.geometry.pcurves.push(Pcurve {
                                            id: pcurve.clone(),
                                            geometry: pcurve_geometry,
                                            metadata: PcurveMetadata::general(None, None, None),
                                        });
                                        let [low, high] = brep.edges[edge].interval;
                                        let range = if runs { [low, high] } else { [high, low] };
                                        pcurves.push(PcurveUse {
                                            parameter_range: DirectedParameterRange::new(range)
                                                .ok(),
                                            ..PcurveUse::new(pcurve)
                                        });
                                    }
                                    Err(_) => {
                                        omitted = omitted.checked_add(1).ok_or_else(|| {
                                            CodecError::malformed(
                                                "solidcraft omitted pcurve count overflow",
                                            )
                                        })?;
                                    }
                                }
                            }
                            Transfer::Omit if record.nurbs.is_some() => {
                                let derived =
                                    edge_carriers[edge].and_then(|(curve_index, interval)| {
                                        let face_surface = sink.geometry.surfaces[surface_index]
                                            .geometry
                                            .solved()?;
                                        let edge_curve =
                                            sink.geometry.curves[curve_index].geometry.solved()?;
                                        carrier::analytic_pcurves(
                                            face_surface,
                                            edge_curve,
                                            interval,
                                            &brep.edges[edge].curve,
                                        )
                                    });
                                match derived {
                                    Some(mut pieces) => {
                                        if !runs {
                                            pieces.reverse();
                                        }
                                        for (piece_index, (pcurve_geometry, [low, high])) in
                                            pieces.into_iter().enumerate()
                                        {
                                            let pcurve = ids.pcurve_piece(
                                                face,
                                                loop_index,
                                                position,
                                                piece_index,
                                            );
                                            sink.geometry.pcurves.push(Pcurve {
                                                id: pcurve.clone(),
                                                geometry: pcurve_geometry,
                                                metadata: PcurveMetadata::general(None, None, None),
                                            });
                                            sink.annotations.exactness(&pcurve, Exactness::Derived);
                                            let range =
                                                if runs { [low, high] } else { [high, low] };
                                            pcurves.push(PcurveUse {
                                                parameter_range: DirectedParameterRange::new(range)
                                                    .ok(),
                                                ..PcurveUse::new(pcurve)
                                            });
                                        }
                                    }
                                    None => {
                                        omitted = omitted.checked_add(1).ok_or_else(|| {
                                            CodecError::malformed(
                                                "solidcraft omitted pcurve count overflow",
                                            )
                                        })?;
                                    }
                                }
                            }
                            Transfer::Omit => {}
                        }
                        sink.geometry.coedges.push(Coedge {
                            pcurves,
                            ..Coedge::new(
                                coedge.clone(),
                                loop_id.clone(),
                                ids.edge(edge),
                                coedge.clone(),
                                if runs {
                                    Sense::Forward
                                } else {
                                    Sense::Reversed
                                },
                            )
                        });
                        ring.push(coedge);
                    }
                    LoopBoundary::Ring(
                        LoopRing::new(ring, Vec::new()).map_err(CodecError::malformed)?,
                    )
                }
            };
            sink.geometry.loops.push(Loop {
                id: loop_id.clone(),
                face: face_id.clone(),
                boundary,
            });
            loops.push(loop_id);
        }
        if record.nurbs.is_some()
            && !matches!(
                record.surface,
                NativeSurface::Spline { .. } | NativeSurface::RationalSpline { .. }
            )
        {
            sink.annotations.exactness(&face_id, Exactness::Derived);
        }
        sink.geometry.faces.push(Face::new(
            face_id,
            ids.shell(shell),
            surface,
            if forward == agrees {
                Sense::Forward
            } else {
                Sense::Reversed
            },
            FaceLoops::unspecified(loops),
        ));
    }
    sink.tally
        .add(SolidcraftLossCode::SurfaceUntyped, untyped_surfaces);
    sink.tally.add(SolidcraftLossCode::PcurveOmitted, omitted);

    let body_coedges = &mut sink.geometry.coedges[coedge_start..];
    cadmpeg_ir::topology::radial_rings::link(body_coedges);
    if !stated_rings.is_empty() {
        let updates: Vec<(usize, usize)> = {
            let mut counts: HashMap<&EdgeId, usize, FastBuildHasher> =
                HashMap::with_hasher(FastBuildHasher::default());
            let mut positions_by_id: HashMap<&CoedgeId, usize, FastBuildHasher> =
                HashMap::with_capacity_and_hasher(body_coedges.len(), FastBuildHasher::default());
            for (at, coedge) in body_coedges.iter().enumerate() {
                let entry = counts.entry(&coedge.edge).or_default();
                *entry = entry.checked_add(1).ok_or_else(|| {
                    CodecError::malformed("solidcraft coedge ring count overflow")
                })?;
                positions_by_id.insert(&coedge.id, at);
            }
            let mut updates = Vec::new();
            for (edge_id, uses) in stated_rings {
                if counts.get(&edge_id).copied() != Some(uses.len()) {
                    invalid_rings = invalid_rings.checked_add(1).ok_or_else(|| {
                        CodecError::malformed("solidcraft invalid ring count overflow")
                    })?;
                    continue;
                }
                for (at, key) in uses.iter().enumerate() {
                    let next_at = at.checked_add(1).filter(|&i| i < uses.len()).unwrap_or(0);
                    let Some(next) = uses.get(next_at) else {
                        continue;
                    };
                    if let (Some(&idx), Some(&next_idx)) = (
                        positions_by_id.get(&ids.coedge(key.0, key.1, key.2)),
                        positions_by_id.get(&ids.coedge(next.0, next.1, next.2)),
                    ) {
                        updates.push((idx, next_idx));
                    }
                }
            }
            updates
        };
        for (idx, next_idx) in updates {
            let next_id = body_coedges[next_idx].id.clone();
            if body_coedges[idx].radial_next != next_id {
                body_coedges[idx].radial_next = next_id;
            }
        }
    }
    sink.tally
        .add(SolidcraftLossCode::EdgeRingInvalid, invalid_rings);

    let body = ids.body();
    let mut region_shells: BTreeMap<usize, Vec<ShellId>> = BTreeMap::new();
    let mut closed = 0_usize;
    for (shell, record) in brep.shells.iter().enumerate() {
        let members = match record {
            NativeShell::Faces { wires, .. } => wires
                .iter()
                .map(|edge| {
                    Ok(ShellMember::WireEdge {
                        id: ids.edge(index(*edge, brep.edges.len(), "edge")?),
                    })
                })
                .collect::<Result<Vec<_>, CodecError>>()?,
            NativeShell::Wire { edges } => edges
                .iter()
                .map(|edge| {
                    Ok(ShellMember::WireEdge {
                        id: ids.edge(index(*edge, brep.edges.len(), "edge")?),
                    })
                })
                .collect::<Result<Vec<_>, CodecError>>()?,
            NativeShell::Vertex { vertex } => vec![ShellMember::FreeVertex {
                id: ids.vertex(index(*vertex, positions.len(), "vertex")?),
            }],
        };
        closed = closed
            .checked_add(usize::from(owner[shell] != 0))
            .ok_or_else(|| CodecError::malformed("SolidCraft closed shell count overflows"))?;
        sink.geometry.shells.push(Shell {
            id: ids.shell(shell),
            region: ids.region(owner[shell]),
            members,
            unstated: None,
        });
        region_shells
            .entry(owner[shell])
            .or_default()
            .push(ids.shell(shell));
    }
    for (region, shells) in region_shells {
        let shells = match brep.regions.get(region) {
            Some(record) if region > 0 => record
                .shells
                .iter()
                .filter_map(|shell| usize::try_from(*shell).ok())
                .filter(|shell| owner.get(*shell) == Some(&region))
                .map(|shell| ids.shell(shell))
                .collect(),
            _ => shells,
        };
        sink.geometry
            .regions
            .push(Region::new(ids.region(region), body.clone(), shells));
    }
    let only_wires = brep
        .shells
        .iter()
        .all(|shell| !matches!(shell, NativeShell::Faces { .. }));
    let wires = brep
        .shells
        .iter()
        .any(|shell| !matches!(shell, NativeShell::Faces { .. }));
    sink.geometry.bodies.push(Body {
        name,
        ..Body::new(
            body.clone(),
            match body_kind(!only_wires, wires, true) {
                BodyKind::Solid => kind_of_closed_parts(closed, brep.shells.len()),
                kind => kind,
            },
        )
    });
    Ok(Some(body))
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use cadmpeg_ir::annotations::AnnotationBuilder;
    use cadmpeg_ir::brep::Topology;
    use cadmpeg_ir::ids::IdentityKey;

    use super::{emit, Brep, Sink, Tally};

    #[test]
    fn an_open_face_beside_a_wire_shell_makes_a_general_body() {
        let brep: Brep = cadmpeg_core::serde_erase::json::from_value(cadmpeg_core::json!({
            "version": 5,
            "tolerance": 1.0e-6,
            "regions": [{"shells": [], "void": true}],
            "shells": [
                {"kind": "faces", "faces": [{"face": 0, "forward": true}], "wires": []},
                {"kind": "wire", "edges": [0]}
            ],
            "faces": [{
                "surface": {"kind": "plane", "origin": [0.0, 0.0, 0.0],
                            "u_axis": [1.0, 0.0, 0.0], "v_axis": [0.0, 1.0, 0.0]},
                "domain": [[0.0, 1.0], [0.0, 1.0]],
                "loops": []
            }],
            "edges": [{
                "curve": {"kind": "line", "start": [0.0, 0.0, 0.0], "end": [1.0, 0.0, 0.0]},
                "interval": [0.0, 1.0],
                "vertices": [0, 1],
                "tolerance": 1.0e-6,
                "uses": []
            }],
            "vertices": [
                {"point": [0.0, 0.0, 0.0], "tolerance": 1.0e-6},
                {"point": [1.0, 0.0, 0.0], "tolerance": 1.0e-6}
            ]
        }))
        .unwrap();
        let mut geometry = Topology::default();
        let mut annotations = AnnotationBuilder::default();
        let mut tally = Tally::default();
        crate::test_support::with_context(|ctx| {
            let mut sink = Sink {
                geometry: &mut geometry,
                annotations: &mut annotations,
                tally: &mut tally,
            };
            emit(ctx, &brep, &IdentityKey::from(0_usize), None, &mut sink).unwrap();
        });
        let kinds: Vec<_> = geometry.bodies.iter().map(|body| body.kind).collect();
        assert_eq!(kinds, [cadmpeg_ir::topology::BodyKind::General]);
    }

    #[test]
    fn a_stated_edge_use_with_a_missing_loop_does_not_break_the_ring() {
        let brep: Brep = cadmpeg_core::serde_erase::json::from_value(cadmpeg_core::json!({
            "version": 5,
            "tolerance": 1.0e-6,
            "regions": [{"shells": [], "void": true}],
            "shells": [{"kind": "faces", "faces": [{"face": 0, "forward": true}], "wires": []}],
            "faces": [{
                "surface": {"kind": "plane", "origin": [0.0, 0.0, 0.0],
                            "u_axis": [1.0, 0.0, 0.0], "v_axis": [0.0, 1.0, 0.0]},
                "domain": [[0.0, 1.0], [0.0, 1.0]],
                "loops": [{"kind": "edges", "edges": [{
                    "edge": 0,
                    "forward": true,
                    "pcurve": {"kind": "spline", "knots": [0.0, 0.0, 1.0, 1.0],
                               "points": [[0.0, 0.0], [1.0, 0.0]]}
                }]}]
            }],
            "edges": [{
                "curve": {"kind": "line", "start": [0.0, 0.0, 0.0], "end": [1.0, 0.0, 0.0]},
                "interval": [0.0, 1.0],
                "vertices": [0, 1],
                "tolerance": 1.0e-6,
                "uses": [
                    {"face": 0, "loop": 0, "position": 0, "upper": true},
                    {"face": 0, "loop": 9, "position": 0, "upper": false}
                ]
            }],
            "vertices": [
                {"point": [0.0, 0.0, 0.0], "tolerance": 1.0e-6},
                {"point": [1.0, 0.0, 0.0], "tolerance": 1.0e-6}
            ]
        }))
        .unwrap();
        let mut geometry = Topology::default();
        let mut annotations = AnnotationBuilder::default();
        let mut tally = Tally::default();
        crate::test_support::with_context(|ctx| {
            let mut sink = Sink {
                geometry: &mut geometry,
                annotations: &mut annotations,
                tally: &mut tally,
            };
            emit(ctx, &brep, &IdentityKey::from(0_usize), None, &mut sink).unwrap();
        });
        let ids: HashSet<_> = geometry.coedges.iter().map(|c| &c.id).collect();
        for coedge in &geometry.coedges {
            assert!(
                ids.contains(&coedge.radial_next),
                "broken radial ring: {} -> {}",
                coedge.id,
                coedge.radial_next
            );
        }
        assert!(tally
            .notes()
            .iter()
            .any(|note| note.code == crate::loss::SolidcraftLossCode::EdgeRingInvalid.kind()));
    }
}
