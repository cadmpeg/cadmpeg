// SPDX-License-Identifier: Apache-2.0
//! Face senses that contradict the loops of their closed shell.
//!
//! A Type 508 loop keeps the face on its left about the support normal, and
//! the Type 510 or Type 514 sense puts that loop into the shell. Where the
//! loops of a closed shell use each edge once in each direction, they agree on
//! one side of the shell. A face whose sense then puts its outer loop
//! clockwise about its own normal states the wrong sense.

use super::super::trimming::winding::{model_loop_winding, BoundaryWinding};
use super::BrepSharedContext;
use cadmpeg_check::draft::ModelDraft;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::identity_hash::FastBuildHasher;
use cadmpeg_ir::ids::ShellId;
use cadmpeg_ir::topology::{Coedge, Edge, Face, FaceBoundary, Loop, Sense};
use std::collections::{BTreeMap, HashMap};

type FastMap<K, V> = HashMap<K, V, FastBuildHasher>;

const PARALLEL_FACE_THRESHOLD: usize = 16;

struct Boundaries<'a> {
    loops: FastMap<&'a str, &'a Loop>,
    coedges: FastMap<&'a str, &'a Coedge>,
    edges: FastMap<&'a str, &'a Edge>,
}

impl Boundaries<'_> {
    /// The sense of `face` that its loops give, where every loop has a winding
    /// and all of them give the same sense.
    fn sense_from_loops(
        &self,
        face: &Face,
        shared: &BrepSharedContext<'_, '_>,
        ctx: &DecodeContext<'_>,
    ) -> Result<Option<Sense>, CodecError> {
        let (outer, inner) = match face.loops.boundary() {
            Some(FaceBoundary::Classified { outer, inner }) => (outer, inner),
            Some(FaceBoundary::Unspecified([only])) => (only, &[][..]),
            _ => return Ok(None),
        };
        let ir = shared.ir;
        let Some(support) = shared
            .surface_positions
            .get(face.surface.as_str())
            .and_then(|position| ir.geometry.surfaces.get(*position))
            .and_then(|surface| surface.geometry.solved())
        else {
            return Ok(None);
        };
        let mut agreed = None;
        for (loop_id, is_outer) in
            std::iter::once((outer, true)).chain(inner.iter().map(|id| (id, false)))
        {
            let Some(curves) = self.loops.get(loop_id.as_str()).and_then(|loop_| {
                loop_
                    .coedges()
                    .iter()
                    .map(|id| {
                        let coedge = self.coedges.get(id.as_str())?;
                        let edge = self.edges.get(coedge.edge.as_str())?;
                        let position = shared.curve_positions.get(edge.curve()?.as_str())?;
                        let curve = ir.geometry.curves.get(*position)?;
                        Some((&curve.geometry, edge.param_range()?.get(), coedge.sense))
                    })
                    .collect::<Option<Vec<_>>>()
            }) else {
                return Ok(None);
            };
            let sense = match model_loop_winding(&curves, is_outer, support, shared.tolerance, ctx)?
            {
                BoundaryWinding::Kept => Sense::Forward,
                BoundaryWinding::Reversed => Sense::Reversed,
                BoundaryWinding::Unresolved(_) => return Ok(None),
            };
            if agreed.is_some_and(|agreed| agreed != sense) {
                return Ok(None);
            }
            agreed = Some(sense);
        }
        Ok(agreed)
    }
}

/// Gives each face of `draft` the sense that its loops give, in each shell
/// where more faces state that sense than state its opposite. Elsewhere the
/// loops may be the side in error, and the faces keep their stated senses.
/// Returns, for each shell changed, the number of faces changed and of faces
/// that agreed.
pub(super) fn settle(
    draft: &mut ModelDraft,
    shared: &BrepSharedContext<'_, '_>,
    ctx: &DecodeContext<'_>,
) -> Result<Vec<(usize, usize)>, CodecError> {
    let topology = draft.geometry();
    let mut loops =
        FastMap::with_capacity_and_hasher(topology.loops.len(), FastBuildHasher::default());
    for item in &topology.loops {
        loops.insert(item.id.as_str(), item);
    }
    let mut coedges =
        FastMap::with_capacity_and_hasher(topology.coedges.len(), FastBuildHasher::default());
    for item in &topology.coedges {
        coedges.insert(item.id.as_str(), item);
    }
    let mut edges =
        FastMap::with_capacity_and_hasher(topology.edges.len(), FastBuildHasher::default());
    for item in &topology.edges {
        edges.insert(item.id.as_str(), item);
    }
    let boundaries = Boundaries {
        loops,
        coedges,
        edges,
    };
    let workers = cadmpeg_core::parallelism().min(topology.faces.len());
    let mut forked = (workers > 1 && topology.faces.len() >= PARALLEL_FACE_THRESHOLD).then(|| {
        ctx.fork_each(workers, &topology.faces, |fork_ctx, face| {
            boundaries.sense_from_loops(face, shared, fork_ctx).ok()
        })
        .into_iter()
    });
    let mut committing = true;
    let mut shells = BTreeMap::<&ShellId, (Vec<usize>, usize)>::new();
    for (position, face) in topology.faces.iter().enumerate() {
        let sense = if let Some(fork) = forked
            .as_mut()
            .and_then(Iterator::next)
            .filter(|fork| committing && ctx.commit_fork(fork))
        {
            fork.value
        } else {
            committing = false;
            boundaries.sense_from_loops(face, shared, ctx)?
        };
        let Some(sense) = sense else {
            continue;
        };
        let (opposed, agreeing) = shells.entry(&face.shell).or_default();
        if sense == face.sense {
            *agreeing += 1;
        } else {
            opposed.push(position);
        }
    }
    let settled = shells
        .into_values()
        .filter(|(opposed, agreeing)| !opposed.is_empty() && opposed.len() < *agreeing)
        .collect::<Vec<_>>();
    let mut changed = Vec::new();
    for (opposed, agreeing) in settled {
        for position in &opposed {
            let face = &mut draft.geometry_mut().faces[*position];
            face.sense = face.sense.reversed();
        }
        changed.push((opposed.len(), agreeing));
    }
    Ok(changed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_ir::geometry::analytic::{LineCurve, PlaneSurface};
    use cadmpeg_ir::geometry::{
        Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
    };
    use cadmpeg_ir::ids::{CoedgeId, CurveId, EdgeId, FaceId, LoopId, SurfaceId};
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::topology::{EdgeCarrier, FaceLoops, LoopBoundary, LoopRing};
    use cadmpeg_ir::CadIr;
    use std::collections::BTreeMap;

    fn build_large_closed_shell_draft(
        face_count: usize,
        opposed_count: usize,
    ) -> (CadIr, ModelDraft) {
        let mut ir = CadIr::empty();
        let plane_id = SurfaceId::mint("test:surface:plane#0").unwrap();
        let plane = PlaneSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap();
        ir.geometry.surfaces.push(Surface {
            id: plane_id.clone(),
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)),
            source_object: None,
        });

        let segments = [
            (Point3::new(0.0, 0.0, 0.0), Vector3::new(1.0, 0.0, 0.0)),
            (Point3::new(1.0, 0.0, 0.0), Vector3::new(0.0, 1.0, 0.0)),
            (Point3::new(1.0, 1.0, 0.0), Vector3::new(-1.0, 0.0, 0.0)),
            (Point3::new(0.0, 1.0, 0.0), Vector3::new(0.0, -1.0, 0.0)),
        ];
        let mut curve_ids = Vec::new();
        for (idx, (origin, dir)) in segments.into_iter().enumerate() {
            let id = CurveId::mint(format!("test:curve:seg#{idx}")).unwrap();
            let line = LineCurve::try_new(origin, dir).unwrap();
            ir.geometry.curves.push(Curve {
                id: id.clone(),
                geometry: CurveGeometry::Solved(SolvedCurveGeometry::Line(line)),
                parameter_range: None,
                source_object: None,
            });
            curve_ids.push(id);
        }

        let mut draft = ModelDraft::new();
        let geom = draft.geometry_mut();
        let shell_id = ShellId::mint("test:brep:shell#0").unwrap();
        let mut edge_ids = Vec::new();
        for (idx, curve_id) in curve_ids.iter().enumerate() {
            let edge_id = EdgeId::mint(format!("test:brep:edge#{idx}")).unwrap();
            geom.edges.push(Edge {
                id: edge_id.clone(),
                ends: None,
                carrier: EdgeCarrier::new(Some(curve_id.clone()), Some([0.0, 1.0])).unwrap(),
                tolerance: None,
            });
            edge_ids.push(edge_id);
        }

        for face_idx in 0..face_count {
            let face_id = FaceId::mint(format!("test:brep:face#{face_idx}")).unwrap();
            let loop_id = LoopId::mint(format!("test:brep:loop#{face_idx}")).unwrap();
            let mut coedge_ids = Vec::new();
            for (seg_idx, edge_id) in edge_ids.iter().enumerate() {
                let coedge_id =
                    CoedgeId::mint(format!("test:brep:coedge#{face_idx}_{seg_idx}")).unwrap();
                geom.coedges.push(Coedge {
                    id: coedge_id.clone(),
                    owner_loop: loop_id.clone(),
                    edge: edge_id.clone(),
                    sense: Sense::Forward,
                    pcurves: Vec::new(),
                    use_curve: None,
                    radial_next: coedge_id.clone(),
                });
                coedge_ids.push(coedge_id);
            }
            let ring = LoopRing::new(coedge_ids, Vec::new()).unwrap();
            geom.loops.push(Loop {
                id: loop_id.clone(),
                face: face_id.clone(),
                boundary: LoopBoundary::Ring(ring),
            });
            let sense = if face_idx < opposed_count {
                Sense::Reversed
            } else {
                Sense::Forward
            };
            geom.faces.push(Face {
                id: face_id,
                shell: shell_id.clone(),
                surface: plane_id.clone(),
                sense,
                loops: FaceLoops::classified(loop_id, Vec::new()),
                name: None,
                color: None,
                tolerance: None,
            });
        }

        (ir, draft)
    }

    #[test]
    fn face_senses_settle_parallel_matches_serial_on_large_shell() {
        let run = |serial: bool| {
            let (ir, mut draft) = build_large_closed_shell_draft(24, 5);
            let surface_positions: BTreeMap<String, usize> = ir
                .geometry
                .surfaces
                .iter()
                .enumerate()
                .map(|(i, s)| (s.id.as_str().to_owned(), i))
                .collect();
            let curve_positions: BTreeMap<String, usize> = ir
                .geometry
                .curves
                .iter()
                .enumerate()
                .map(|(i, c)| (c.id.as_str().to_owned(), i))
                .collect();
            let shell_definitions = BTreeMap::new();
            let faces = BTreeMap::new();
            let loops = BTreeMap::new();
            let vertex_lists = BTreeMap::new();
            let edge_lists = BTreeMap::new();
            let shared = BrepSharedContext {
                ir: &ir,
                surface_positions: &surface_positions,
                curve_positions: &curve_positions,
                shell_definitions: &shell_definitions,
                faces: &faces,
                loops: &loops,
                vertex_lists: &vertex_lists,
                edge_lists: &edge_lists,
                factor: 1.0,
                tolerance: 1.0e-6,
                _marker: std::marker::PhantomData,
            };
            let changed = crate::test_support::with_service_context(&[], |ctx| {
                if serial {
                    cadmpeg_core::parallelism::serially(|| settle(&mut draft, &shared, ctx))
                } else {
                    settle(&mut draft, &shared, ctx)
                }
            })
            .expect("settle");
            let senses: Vec<Sense> = draft
                .geometry()
                .faces
                .iter()
                .map(|face| face.sense)
                .collect();
            (changed, senses)
        };

        let (serial_changed, serial_senses) = run(true);
        let (parallel_changed, parallel_senses) = run(false);
        assert_eq!(serial_changed, vec![(5, 19)]);
        assert_eq!(parallel_changed, serial_changed);
        assert_eq!(serial_senses, vec![Sense::Forward; 24]);
        assert_eq!(parallel_senses, serial_senses);
    }
}
