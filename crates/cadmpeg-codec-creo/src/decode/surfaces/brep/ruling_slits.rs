// SPDX-License-Identifier: Apache-2.0
//! Loops that run along one cylinder ruling and back.

use std::collections::BTreeMap;
use std::num::NonZeroU32;

use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::math::period::nearest_turn;
use cadmpeg_ir::math::Point3;

use super::{NativePcurveCandidates, EPS_GEOMETRY_AGREE, EPS_PARAMETER_AGREE};
use crate::container::ContainerScan;
use crate::surface::SurfaceKind;
use crate::topology::{HalfEdgeId, HalfEdgeVertexIncidence, Loop};
use cadmpeg_core::decode::exactly_one;

/// A face with the evidence that places its loops.
pub(super) struct SlitFace<'input> {
    pub(super) face_id: u32,
    pub(super) surface: &'input SurfaceGeometry,
    pub(super) incidence: &'input BTreeMap<HalfEdgeId, &'input HalfEdgeVertexIncidence>,
    pub(super) solved_vertices: &'input BTreeMap<u32, [f64; 3]>,
    pub(super) native_pcurves: &'input NativePcurveCandidates,
}

/// Remove the slits beside a remaining loop, and return their curves.
pub(super) fn take(scan: &ContainerScan, face: &SlitFace<'_>, loops: &mut Vec<&Loop>) -> Vec<u32> {
    let slits: Vec<[u32; 2]> = loops
        .iter()
        .filter_map(|lp| slit_curves(scan, face, lp))
        .collect();
    if slits.is_empty() || slits.len() == loops.len() {
        return Vec::new();
    }
    loops.retain(|lp| slit_curves(scan, face, lp).is_none());
    slits.into_iter().flatten().collect()
}

/// The curves of a two-edge loop between a cylinder and a plane whose ends lie
/// on one ruling. The plane holds both ends, so it holds the ruling, and each
/// edge is the same segment of it.
fn slit_curves(scan: &ContainerScan, face: &SlitFace<'_>, lp: &Loop) -> Option<[u32; 2]> {
    let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder)) = face.surface else {
        return None;
    };
    let [first, second] = lp.half_edges() else {
        return None;
    };
    let curves = [first.curve_id, second.curve_id];
    let plane = opposite_face(scan, first.curve_id, face.face_id)?;
    (first.curve_id != second.curve_id
        && opposite_face(scan, second.curve_id, face.face_id)? == plane
        && crate::surface::unique_surface_row(&scan.surfaces.rows, plane)?.kind
            == SurfaceKind::Plane)
        .then_some(())?;
    let stated_boundary = scan.surfaces.contours.iter().any(|contour| {
        contour.surface_id == face.face_id && curves.contains(&contour.curve_header_id)
    });
    (!stated_boundary).then_some(())?;

    let ends = |half_edge: &HalfEdgeId| {
        let binding = face.incidence.get(half_edge)?;
        Some([binding.start_vertex_id, binding.end_vertex_id?])
    };
    let [start, end] = ends(first)?;
    (ends(second)? == [end, start]).then_some(())?;
    let position = |vertex: NonZeroU32| face.solved_vertices.get(&vertex.get()).copied();
    let points = [position(start)?, position(end)?];
    let scale = points
        .iter()
        .flatten()
        .map(|value| value.abs())
        .fold(1.0, f64::max);
    let [start, end] = points.map(Point3::from);
    let chord = end.vector_from(start);
    let tolerance = EPS_GEOMETRY_AGREE * scale;
    let on_ruling = chord.cross(*cylinder.frame().axis().as_raw()).norm() <= tolerance;
    (on_ruling && chord.norm() > tolerance).then_some(())?;

    let paths_agree = curves
        .iter()
        .filter_map(|curve_id| face.native_pcurves.get(&(*curve_id, face.face_id)))
        .flatten()
        .all(|([[u0, v0], [u1, v1]], _)| {
            let lifted = nearest_turn(*u1, *u0, std::f64::consts::TAU);
            (lifted - u0).abs() <= EPS_PARAMETER_AGREE && (v1 - v0).abs() > EPS_PARAMETER_AGREE
        });
    paths_agree.then_some(curves)
}

fn opposite_face(scan: &ContainerScan, curve_id: u32, face_id: u32) -> Option<u32> {
    let row = exactly_one(
        scan.curves
            .joined_topology_rows()
            .filter(|row| row.id == curve_id),
    )?;
    let [first, second] = row.faces;
    let [first, second] = [first?.get(), second?.get()];
    match (first == face_id, second == face_id) {
        (true, false) => Some(second),
        (false, true) => Some(first),
        _ => None,
    }
}

pub(super) fn native_loss(face_id: u32, curves: &[u32]) -> cadmpeg_ir::report::loss::LossNote {
    crate::loss::CreoLossCode::TopologyRulingSlitNative.note(format!(
        "source face {face_id} has a loop that runs along one ruling and back; it encloses no \
         area, and its source curves {curves:?} remain native"
    ))
}
