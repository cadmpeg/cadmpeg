// SPDX-License-Identifier: Apache-2.0
//! The direction in which the section parameter of a blend runs
//! (`parasolid.md` §6.5).

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::eval::decode;
use cadmpeg_ir::geometry::legacy_cache::FitTolerance;
use cadmpeg_ir::geometry::nurbs::{NurbsPoleGrid, NurbsSurface, NurbsSurfaceAxis};
use cadmpeg_ir::geometry::pcurve::PcurveGeometry;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::ids::SurfaceId;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::topology::owners::loops_from_faces;
use cadmpeg_ir::topology::{Coedge, Edge, Face, Loop, Point, Vertex};
use cadmpeg_ir::units::{binding_allowance, Tolerances};

use crate::xt::emitted::evaluate::finite;

type HashMap<K, V> = std::collections::HashMap<K, V, cadmpeg_ir::identity_hash::FastBuildHasher>;

/// A stored pcurve over the interval that its coedge states, from the first
/// to the second of `ends`.
struct DirectedUse<'a> {
    geometry: &'a PcurveGeometry,
    interval: [f64; 2],
    ends: [Point3; 2],
    /// The stated tolerances of the edge, its vertices, the face and the pcurve.
    tolerances: [Option<f64>; 5],
}

/// The records that the directed uses on a blend come from.
#[derive(Clone, Copy)]
pub(super) struct UseSources<'a> {
    pub(super) faces: &'a [Face],
    pub(super) loops: &'a [Loop],
    pub(super) coedges: &'a [Coedge],
    pub(super) edges: &'a [Edge],
    pub(super) vertices: &'a [Vertex],
    pub(super) points: &'a [Point],
    pub(super) pcurves: &'a [cadmpeg_ir::geometry::pcurve::Pcurve],
}

/// The pcurve uses with a stated interval, by the surface of their face.
pub(super) struct DirectedUses<'a>(HashMap<&'a SurfaceId, Vec<DirectedUse<'a>>>);

impl<'a> DirectedUses<'a> {
    pub(super) fn new(sources: UseSources<'a>) -> Self {
        let faces: HashMap<_, _> = sources.faces.iter().map(|face| (&face.id, face)).collect();
        let loop_faces = loops_from_faces(&faces, sources.loops);
        let edges: HashMap<_, _> = sources.edges.iter().map(|edge| (&edge.id, edge)).collect();
        let points: HashMap<_, _> = sources
            .points
            .iter()
            .map(|point| (&point.id, point.position().get()))
            .collect();
        let vertices: HashMap<_, _> = sources
            .vertices
            .iter()
            .filter_map(|vertex| {
                Some((&vertex.id, (*points.get(&vertex.point)?, vertex.tolerance)))
            })
            .collect();
        let pcurves: HashMap<_, _> = sources
            .pcurves
            .iter()
            .map(|pcurve| (&pcurve.id, pcurve))
            .collect();
        let mut uses: HashMap<_, Vec<_>> = HashMap::default();
        for coedge in sources.coedges {
            let [used] = &coedge.pcurves[..] else {
                continue;
            };
            let read = || {
                let face: &'a Face = loop_faces.get(&coedge.owner_loop).copied()?;
                let edge = edges.get(&coedge.edge)?;
                let ends = edge.ends.as_ref()?;
                let ends = [&ends.start, &ends.end].map(|vertex| vertices.get(vertex).copied());
                let [start, end] = coedge.sense.along(ends);
                let ((start, at_start), (end, at_end)) = (start?, end?);
                let pcurve = pcurves.get(&used.pcurve)?;
                let [edge, start_vertex, end_vertex, face_tolerance] =
                    [edge.tolerance, at_start, at_end, face.tolerance]
                        .map(|tolerance| tolerance.map(PositiveLength::get));
                let fit = pcurve.fit_tolerance().map(FitTolerance::get);
                let directed = DirectedUse {
                    geometry: &pcurve.geometry,
                    interval: used.parameter_range?.endpoints(),
                    ends: [start, end],
                    tolerances: [edge, start_vertex, end_vertex, face_tolerance, fit],
                };
                Some((&face.surface, directed))
            };
            if let Some((surface, directed)) = read() {
                uses.entry(surface).or_default().push(directed);
            }
        }
        Self(uses)
    }

    /// `cache` with its section parameter turned round, where the pcurves on
    /// `surface` state the other direction: at least one runs between its
    /// vertices only on the turned surface, and none only on `cache`.
    pub(super) fn turned(
        &self,
        ctx: &DecodeContext<'_>,
        surface: &SurfaceId,
        cache: &SolvedSurfaceGeometry,
        fit_tolerance: f64,
    ) -> Result<Option<SolvedSurfaceGeometry>, CodecError> {
        let (Some(uses), SolvedSurfaceGeometry::Nurbs(cache)) = (self.0.get(surface), cache) else {
            return Ok(None);
        };
        let Some(turned) = section_turned(cache) else {
            return Ok(None);
        };
        let mut states = false;
        for directed in uses {
            let as_solved = directed.runs_on(ctx, cache, fit_tolerance)?;
            let as_turned = directed.runs_on(ctx, &turned, fit_tolerance)?;
            match (as_solved, as_turned) {
                (true, false) => return Ok(None),
                (false, true) => states = true,
                _ => {}
            }
        }
        Ok(states.then_some(SolvedSurfaceGeometry::Nurbs(turned)))
    }
}

impl DirectedUse<'_> {
    fn runs_on(
        &self,
        ctx: &DecodeContext<'_>,
        surface: &NurbsSurface,
        fit_tolerance: f64,
    ) -> Result<bool, CodecError> {
        let linear = Tolerances::default().linear;
        let allowed = binding_allowance(linear, &self.tolerances) + fit_tolerance;
        for (parameter, end) in self.interval.into_iter().zip(self.ends) {
            let Some(uv) = finite(decode::pcurve_uv(ctx, self.geometry, parameter))? else {
                return Ok(false);
            };
            let uv = uv.get();
            let image = finite(decode::nurbs_surface_point(ctx, surface, uv.u, uv.v))?;
            let reaches = image.is_some_and(|image| image.get().distance(end) <= allowed);
            if !reaches {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

/// `surface` with its second parameter reflected over its knots. The oriented
/// normal stays the same.
fn section_turned(surface: &NurbsSurface) -> Option<NurbsSurface> {
    fn reversed<T: Clone>(rows: &[Vec<T>]) -> Vec<Vec<T>> {
        let row = |row: &Vec<T>| row.iter().rev().cloned().collect();
        rows.iter().map(row).collect()
    }
    let knots = surface.v_knots().as_slice();
    let (first, last) = (*knots.first()?, *knots.last()?);
    let knots = knots
        .iter()
        .rev()
        .map(|knot| first + last - knot)
        .collect::<Vec<_>>();
    let poles = match surface.pole_grid() {
        NurbsPoleGrid::Polynomial { rows } => NurbsPoleGrid::Polynomial {
            rows: reversed(rows),
        },
        NurbsPoleGrid::Rational { rows } => NurbsPoleGrid::Rational {
            rows: reversed(rows),
        },
    };
    NurbsSurface::new(
        NurbsSurfaceAxis::new(
            surface.u_degree(),
            surface.u_knots().as_slice().to_vec(),
            surface.u_periodic(),
        ),
        NurbsSurfaceAxis::new(surface.v_degree(), knots, surface.v_periodic()),
        poles,
        !surface.normal_reversed(),
    )
    .ok()
}
