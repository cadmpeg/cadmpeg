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
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

use std::collections::{BTreeMap, HashMap, HashSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::annotations::AnnotationBuilder;
use cadmpeg_ir::brep::Topology;
use cadmpeg_ir::eval::{decode::pcurve_uv, finite_or_refusal};
use cadmpeg_ir::geometry::pcurve::{Pcurve, PcurveGeometry, PcurveMetadata};
use cadmpeg_ir::geometry::periods::LoopWalk;
use cadmpeg_ir::geometry::{Curve, CurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry};
use cadmpeg_ir::identity_hash::FastBuildHasher;
use cadmpeg_ir::ids::{
    BodyId, CoedgeId, CurveId, EdgeId, FaceId, IdentityKey, LoopId, PcurveId, PointId, RegionId,
    ShellId, SurfaceId, VertexId,
};
use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::DirectedParameterRange;
use cadmpeg_ir::scalar::FinitePoint2;
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::scalar::ParameterInterval;
use cadmpeg_ir::scalar::PositiveLength;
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

    let mut owner: Vec<Option<usize>> =
        ctx.alloc_filled(brep.shells.len(), None, "solidcraft shell owners")?;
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

    let mut face_use: Vec<Option<(usize, bool)>> =
        ctx.alloc_filled(brep.faces.len(), None, "solidcraft face uses")?;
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
        let mut uses: Vec<UseKey> = Vec::new();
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

    let mut positions = Vec::new();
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
    let mut edge_carriers: Vec<Option<(usize, [f64; 2])>> = Vec::new();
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
        let mut loops = Vec::new();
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
                    let mut ring = Vec::new();
                    let first_coedge = sink.geometry.coedges.len();
                    let first_pcurve = sink.geometry.pcurves.len();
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
                    if let (Transfer::Omit, Some(surface)) = (
                        transfer,
                        sink.geometry.surfaces[surface_index].geometry.solved(),
                    ) {
                        join_loop_pcurves(
                            ctx,
                            LoopWalk::on(surface),
                            &sink.geometry.coedges[first_coedge..],
                            &mut sink.geometry.pcurves[first_pcurve..],
                        )?;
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
    let mut solid = false;
    let mut open = false;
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
        if owner[shell] == 0 {
            open = true;
        } else {
            solid = true;
        }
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
    sink.geometry.bodies.push(Body {
        name,
        ..Body::new(
            body.clone(),
            match (solid, open) {
                (true, false) => BodyKind::Solid,
                (false, true) if only_wires => BodyKind::Wire,
                (false, true) => BodyKind::Sheet,
                _ => BodyKind::General,
            },
        )
    });
    Ok(Some(body))
}

/// Moves the derived pcurves of one loop by whole periods so that each starts
/// where the one before it ends. `pcurves` holds the pcurves of `coedges` in
/// ring order. A polar pcurve states its angle by its shape and keeps its
/// place, so the walk starts at one where the loop has one.
fn join_loop_pcurves(
    ctx: &DecodeContext<'_>,
    mut walk: LoopWalk,
    coedges: &[Coedge],
    pcurves: &mut [Pcurve],
) -> Result<(), CodecError> {
    let mut chain: Vec<Option<(usize, [[f64; 2]; 2])>> = Vec::new();
    let mut at = 0_usize;
    for coedge in coedges {
        if coedge.pcurves.is_empty() {
            chain.push(None);
        }
        for used in &coedge.pcurves {
            let mut ends = None;
            if let (Some(pcurve), Some(range)) = (pcurves.get(at), used.parameter_range) {
                let [from, to] = range.endpoints();
                let uv = |t| finite_or_refusal(pcurve_uv(ctx, &pcurve.geometry, t));
                if let (Some(from), Some(to)) = (uv(from)?, uv(to)?) {
                    ends = Some((at, [from, to].map(|end| [end.get().u, end.get().v])));
                }
            }
            chain.push(ends);
            at = at
                .checked_add(1)
                .ok_or_else(|| CodecError::malformed("solidcraft loop pcurve count overflow"))?;
        }
    }
    let anchor = chain
        .iter()
        .position(|link| {
            link.is_some_and(|(at, _)| {
                pcurves
                    .get(at)
                    .is_some_and(|pcurve| !matches!(pcurve.geometry, PcurveGeometry::Nurbs { .. }))
            })
        })
        .unwrap_or(0);
    let (before, from_anchor) = chain.split_at(anchor);
    for link in from_anchor.iter().chain(before) {
        let Some((at, ends)) = *link else {
            walk.break_off();
            continue;
        };
        let shift = match pcurves.get_mut(at).map(|pcurve| &mut pcurve.geometry) {
            Some(PcurveGeometry::Nurbs { nurbs }) => {
                let [u, v] = walk.joint(ends).shift;
                if [u, v] != [0.0; 2] {
                    nurbs.try_map_control_points_in_place(|pole| {
                        let pole = pole.get();
                        FinitePoint2::new(Point2::new(pole.u + u, pole.v + v)).ok_or_else(|| {
                            CodecError::malformed("solidcraft moved pcurve pole is not finite")
                        })
                    })?;
                }
                [u, v]
            }
            _ => [0.0; 2],
        };
        walk.advance(ends, shift);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use cadmpeg_ir::annotations::AnnotationBuilder;
    use cadmpeg_ir::brep::Topology;
    use cadmpeg_ir::ids::IdentityKey;

    use super::{emit, Brep, Sink, Tally};

    #[test]
    fn the_derived_pcurves_of_a_loop_across_the_seam_meet() {
        let (sine, cosine) = 0.5_f64.sin_cos();
        let frame = |z: f64| {
            cadmpeg_core::json!({"origin": [0.0, 0.0, z],
                                 "x_axis": [1.0, 0.0, 0.0], "y_axis": [0.0, 1.0, 0.0]})
        };
        let arc = |z: f64, vertices: [u32; 2]| {
            cadmpeg_core::json!({"curve": {"kind": "circle", "frame": frame(z), "radius": 1.0},
                                 "interval": [-0.5, 0.5], "vertices": vertices,
                                 "tolerance": 1.0e-6, "uses": []})
        };
        let ruling = |y: f64, vertices: [u32; 2]| {
            cadmpeg_core::json!({"curve": {"kind": "line", "start": [cosine, y, 0.0],
                                           "end": [cosine, y, 1.0]},
                                 "interval": [0.0, 1.0], "vertices": vertices,
                                 "tolerance": 1.0e-6, "uses": []})
        };
        let vertex =
            |y: f64, z: f64| cadmpeg_core::json!({"point": [cosine, y, z], "tolerance": 1.0e-6});
        let side = |edge: u32, forward: bool| {
            cadmpeg_core::json!({"edge": edge, "forward": forward,
                                 "pcurve": {"kind": "spline", "knots": [0.0, 0.0, 1.0, 1.0],
                                            "points": [[0.0, 0.0], [1.0, 0.0]]}})
        };
        let brep: Brep = cadmpeg_core::serde_erase::json::from_value(cadmpeg_core::json!({
            "version": 5,
            "tolerance": 1.0e-6,
            "regions": [{"shells": [], "void": true}],
            "shells": [{"kind": "faces", "faces": [{"face": 0, "forward": true}], "wires": []}],
            "faces": [{
                "surface": {"kind": "cylinder", "frame": frame(0.0), "radius": 1.0},
                "nurbs": {"kind": "spline", "u_knots": [0.0, 0.0, 1.0, 1.0],
                          "v_knots": [0.0, 0.0, 1.0, 1.0],
                          "points": [[[1.0, -0.5, 0.0], [1.0, -0.5, 1.0]],
                                     [[1.0, 0.5, 0.0], [1.0, 0.5, 1.0]]]},
                "domain": [[0.0, 1.0], [0.0, 1.0]],
                "loops": [{"kind": "edges", "edges": [
                    side(0, true), side(1, true), side(2, false), side(3, false)
                ]}]
            }],
            "edges": [
                arc(0.0, [0, 1]), ruling(sine, [1, 2]), arc(1.0, [3, 2]), ruling(-sine, [0, 3])
            ],
            "vertices": [
                vertex(-sine, 0.0), vertex(sine, 0.0), vertex(sine, 1.0), vertex(-sine, 1.0)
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
        let ends: Vec<[[f64; 2]; 2]> = geometry
            .coedges
            .iter()
            .map(|coedge| {
                let used = &coedge.pcurves[0];
                let pcurve = geometry
                    .pcurves
                    .iter()
                    .find(|pcurve| pcurve.id == used.pcurve)
                    .unwrap();
                used.parameter_range.unwrap().endpoints().map(|t| {
                    let uv = crate::test_support::with_context(|ctx| {
                        cadmpeg_ir::eval::decode::pcurve_uv(ctx, &pcurve.geometry, t).unwrap()
                    });
                    [uv.get().u, uv.get().v]
                })
            })
            .collect();
        assert_eq!(ends.len(), 4);
        for (at, [_, end]) in ends.iter().enumerate() {
            let [start, _] = ends[(at + 1) % ends.len()];
            assert!(
                (end[0] - start[0]).abs() < 1.0e-9 && (end[1] - start[1]).abs() < 1.0e-9,
                "use {at} ends at {end:?} and the next starts at {start:?}"
            );
        }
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
