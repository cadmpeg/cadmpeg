// SPDX-License-Identifier: Apache-2.0
//! Corroborate the model-space vertex independently of the lifted edge ends.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::math::Point3;
use cadmpeg_ir::units::COINCIDENCE_TOLERANCE;

use super::super::{curve_point, Patch, GAP_MM};
use super::ANCHOR_AGREEMENT_MM;

// resource-cap: MAX_ENDPOINT_GAP_MM = N
const MAX_ENDPOINT_GAP_MM: f64 = 0.005;
const SAME_STATION_MM: f64 = 1.0e-6;

#[derive(Clone, Copy)]
struct Site {
    face: usize,
    edge: usize,
    point: Point3,
    primary: bool,
    affine: bool,
}

#[derive(Default)]
pub(super) struct EndpointSites {
    by_vertex: BTreeMap<((usize, usize), usize), Vec<Site>>,
}

impl EndpointSites {
    pub(super) fn record(
        &mut self,
        body: (usize, usize),
        face: usize,
        (vertex, edge, point, primary, affine): (usize, usize, Point3, bool, bool),
    ) {
        self.by_vertex
            .entry((body, vertex))
            .or_default()
            .push(Site {
                face,
                edge,
                point,
                primary,
                affine,
            });
    }

    pub(super) fn plane_refit_sites(
        &self,
        patches: &[Patch],
    ) -> BTreeMap<usize, BTreeMap<usize, Point3>> {
        use cadmpeg_ir::geometry::SolvedSurfaceGeometry;

        let mut disputed = BTreeMap::<_, Vec<_>>::new();
        for patch in patches {
            if !matches!(patch.surface, SolvedSurfaceGeometry::Plane(_)) {
                continue;
            }
            for side in &patch.sides {
                for (vertex, point) in side.vertices {
                    let key = (patch.body, vertex);
                    if let Some(sites) = self.by_vertex.get(&key) {
                        for site in sites.iter().filter(|site| {
                            site.primary
                                && site.face == patch.face
                                && site.edge == side.edge
                                && site.point.distance(point) > GAP_MM
                        }) {
                            disputed.entry((key, side.edge)).or_default().push(*site);
                        }
                    }
                }
            }
        }

        let mut witnesses = BTreeMap::<usize, BTreeMap<usize, Option<Point3>>>::new();
        for patch in patches {
            for side in &patch.sides {
                for (vertex, point) in side.vertices {
                    let Some(sites) = disputed.get(&((patch.body, vertex), side.edge)) else {
                        continue;
                    };
                    for site in sites.iter().filter(|site| {
                        site.face != patch.face && site.point.distance(point) <= ANCHOR_AGREEMENT_MM
                    }) {
                        witnesses
                            .entry(site.face)
                            .or_default()
                            .entry(vertex)
                            .and_modify(|prior| {
                                if prior
                                    .is_some_and(|p| p.distance(site.point) > ANCHOR_AGREEMENT_MM)
                                {
                                    *prior = None;
                                }
                            })
                            .or_insert(Some(site.point));
                    }
                }
            }
        }
        witnesses
            .into_iter()
            .map(|(face, vertices)| {
                (
                    face,
                    vertices
                        .into_iter()
                        .filter_map(|(id, point)| Some((id, point?)))
                        .collect(),
                )
            })
            .collect()
    }

    pub(super) fn resolve(self, patches: &mut [Patch]) {
        let mut anchors = BTreeMap::new();
        let mut affine_anchors = BTreeMap::<_, (Point3, Vec<Point3>)>::new();
        let mut boundary_anchors = BTreeMap::<_, (Point3, Vec<Point3>)>::new();
        for (key, sites) in self.by_vertex {
            if let Some(point) = corroborate(&sites) {
                anchors.insert(key, point);
            } else if let Some(point) = corroborate_affine(&sites) {
                affine_anchors.insert(key, (point, Vec::new()));
            } else if let Some(point) = boundary_station(&sites) {
                boundary_anchors.insert(key, (point, Vec::new()));
            }
        }
        let mut disputed = BTreeSet::new();
        for patch in &*patches {
            for side in &patch.sides {
                let parameters = side.curve.full_knot_endpoints().endpoints();
                for (&(vertex, point), parameter) in side.vertices.iter().zip(parameters) {
                    let key = (patch.body, vertex);
                    if let Some(anchor) = anchors.get(&key) {
                        let distance = anchor.distance(point);
                        if distance > MAX_ENDPOINT_GAP_MM {
                            anchors.remove(&key);
                        } else if distance > GAP_MM {
                            disputed.insert(key);
                        }
                    }
                    if let Some((_, ends)) = boundary_anchors.get_mut(&key) {
                        ends.push(point);
                        if let Some(end) = curve_point(&side.curve, parameter) {
                            ends.push(end);
                        } else {
                            boundary_anchors.remove(&key);
                        }
                    }
                    if let Some((_, ends)) = affine_anchors.get_mut(&key) {
                        if let Some(end) = curve_point(&side.curve, parameter) {
                            ends.push(end);
                        } else {
                            affine_anchors.remove(&key);
                        }
                    }
                }
            }
        }
        let mut affine_resolved = BTreeSet::new();
        for (key, (point, ends)) in affine_anchors {
            if let Some(point) = fit_affine_vertex(point, &ends) {
                disputed.insert(key);
                affine_resolved.insert(key);
                anchors.insert(key, point);
            }
        }
        let mut boundary_resolved = BTreeSet::new();
        for (key, (point, ends)) in boundary_anchors {
            if let Some(point) = fit_boundary_vertex(point, &ends) {
                disputed.insert(key);
                boundary_resolved.insert(key);
                anchors.insert(key, point);
            }
        }
        for patch in patches {
            for (vertex, point) in patch.sides.iter_mut().flat_map(|side| &mut side.vertices) {
                let key = (patch.body, *vertex);
                if let Some(anchor) = anchors.get(&key).filter(|_| disputed.contains(&key)) {
                    if affine_resolved.contains(&key) {
                        patch.recovery.affine_vertex_shift_mm = patch
                            .recovery
                            .affine_vertex_shift_mm
                            .max(point.distance(*anchor));
                    }
                    if boundary_resolved.contains(&key) {
                        patch.recovery.endpoint_vertex_shift = patch
                            .recovery
                            .endpoint_vertex_shift
                            .max(point.distance(*anchor));
                    }
                    *point = *anchor;
                }
            }
        }
    }
}

fn boundary_station(sites: &[Site]) -> Option<Point3> {
    let first = sites.first()?;
    if sites.iter().any(|site| site.face != first.face)
        || sites
            .iter()
            .map(|site| site.edge)
            .collect::<BTreeSet<_>>()
            .len()
            != 2
    {
        return None;
    }
    let mut primary = sites.iter().filter(|site| site.primary);
    let point = primary.next()?.point;
    primary
        .all(|site| site.point.distance(point) <= SAME_STATION_MM)
        .then_some(point)
}

fn fit_boundary_vertex(point: Point3, ends: &[Point3]) -> Option<Point3> {
    let (end, gap) = ends
        .iter()
        .map(|&end| (end, end.distance(point)))
        .max_by(|a, b| a.1.total_cmp(&b.1))?;
    if gap <= GAP_MM {
        return None;
    }
    let center = Point3::new(
        point.x.midpoint(end.x),
        point.y.midpoint(end.y),
        point.z.midpoint(end.z),
    );
    (point.distance(center) <= GAP_MM && ends.iter().all(|end| end.distance(center) <= GAP_MM))
        .then_some(center)
}

// A pair of explicit stations can establish the point. When only one is
// explicit, require the same station on both charts and another shared edge
// that corroborates the position.
fn corroborate(sites: &[Site]) -> Option<Point3> {
    let mut result = None::<Point3>;
    for site in sites.iter().filter(|site| site.primary) {
        let agrees = |other: &&Site| other.point.distance(site.point) <= ANCHOR_AGREEMENT_MM;
        let peers = sites.iter().filter(agrees).collect::<Vec<_>>();
        let same_edge = peers.iter().any(|peer| {
            peer.edge == site.edge
                && peer.face != site.face
                && peer.point.distance(site.point) <= SAME_STATION_MM
        });
        let dual_primary = peers
            .iter()
            .any(|peer| peer.edge == site.edge && peer.face != site.face && peer.primary);
        let another_edge = peers.iter().any(|peer| {
            peer.edge != site.edge
                && peers.iter().any(|other| {
                    other.edge == peer.edge
                        && other.face != peer.face
                        && other.point.distance(peer.point) <= SAME_STATION_MM
                })
        });
        if !(dual_primary || (same_edge && another_edge)) {
            continue;
        }
        if let Some(previous) = result {
            if previous.distance(site.point) > ANCHOR_AGREEMENT_MM {
                return None;
            }
        } else {
            result = Some(site.point);
        }
    }
    result
}

// Two affine-mapped edges must independently corroborate the station on
// their opposite face charts before the station can resolve conflicting lifts.
fn corroborate_affine(sites: &[Site]) -> Option<Point3> {
    let mut result: Option<Point3> = None;
    for site in sites.iter().filter(|site| site.affine) {
        let matching = sites
            .iter()
            .filter(|other| other.affine && other.point.distance(site.point) <= SAME_STATION_MM)
            .collect::<Vec<_>>();
        let confirmed = |site: &Site| {
            matching
                .iter()
                .any(|other| other.edge == site.edge && other.face != site.face)
        };
        if !confirmed(site)
            || !matching
                .iter()
                .any(|other| other.edge != site.edge && confirmed(other))
        {
            continue;
        }
        if let Some(prior) = result {
            if prior.distance(site.point) > ANCHOR_AGREEMENT_MM {
                return None;
            }
        } else {
            result = Some(site.point);
        }
    }
    result
}

// Keep the vertex within half the fit allowance of the mapped station and
// inside the coincidence bound of each independently lifted edge endpoint.
fn fit_affine_vertex(point: Point3, ends: &[Point3]) -> Option<Point3> {
    let (end, gap) = ends
        .iter()
        .map(|&end| (end, end.distance(point)))
        .max_by(|a, b| a.1.total_cmp(&b.1))?;
    let limit = COINCIDENCE_TOLERANCE - GAP_MM / 10.0;
    let movement = (gap - limit).max(0.0);
    if gap <= MAX_ENDPOINT_GAP_MM || movement > GAP_MM / 2.0 {
        return None;
    }
    let vertex = point.translated(end.vector_from(point), movement / gap);
    ends.iter()
        .all(|&end| end.distance(vertex) <= COINCIDENCE_TOLERANCE)
        .then_some(vertex)
}

#[cfg(test)]
mod tests {
    use super::super::super::SheetBoundaryRecovery;
    use super::*;

    #[test]
    fn plane_refit_requires_an_independent_body_local_shared_edge_witness() {
        use super::super::super::{line_pcurve, Use};
        use cadmpeg_ir::geometry::{
            analytic::PlaneSurface, nurbs::NurbsCurve, SolvedSurfaceGeometry,
        };
        use cadmpeg_ir::math::Vector3;
        let patch = |face, body, edge, point: Point3| {
            let end = Point3::new(point.x + 1.0, point.y, point.z);
            Patch {
                face,
                body,
                forward: true,
                sense_inferred: false,
                surface_fit: None,
                recovery: SheetBoundaryRecovery::default(),
                priority: 0,
                inner_starts: vec![],
                surface: SolvedSurfaceGeometry::Plane(
                    PlaneSurface::try_new(
                        Point3::new(0.0, 0.0, 0.0),
                        Vector3::new(0.0, 0.0, 1.0),
                        Vector3::new(1.0, 0.0, 0.0),
                    )
                    .expect("plane"),
                ),
                sides: vec![Use {
                    edge,
                    vertices: [(7, point), (8, end)],
                    curve: NurbsCurve::from_lanes(
                        1,
                        vec![0.0, 0.0, 1.0, 1.0],
                        vec![point, end],
                        None,
                        false,
                    )
                    .expect("edge"),
                    pcurve: line_pcurve([0.0, 1.0], [[point.x, point.y], [end.x, end.y]])
                        .expect("pcurve"),
                    forward: true,
                    inferred_accuracy: None,
                    lift_error_mm: 0.0,
                }],
            }
        };
        let origin = Point3::new(0.0, 0.0, 0.0);
        let station = Point3::new(0.003, 0.0, 0.0);
        let source = || patch(1, (0, 10), 5, origin);
        let peer = || patch(2, (0, 10), 5, station);
        let mut sites = EndpointSites::default();
        sites.record((0, 10), 1, (7, 5, station, true, false));
        assert!(sites
            .plane_refit_sites(std::slice::from_ref(&source()))
            .is_empty());
        assert_eq!(
            sites.plane_refit_sites(&[source(), peer()]),
            BTreeMap::from([(1, BTreeMap::from([(7, station)]))])
        );
        for unrelated in [
            patch(2, (0, 20), 5, station),
            patch(2, (0, 10), 6, station),
            patch(1, (0, 10), 5, station),
            patch(2, (0, 10), 5, Point3::new(0.02, 0.0, 0.0)),
        ] {
            assert!(sites.plane_refit_sites(&[source(), unrelated]).is_empty());
        }
        let mut nonprimary = EndpointSites::default();
        nonprimary.record((0, 10), 1, (7, 5, station, false, false));
        assert!(nonprimary.plane_refit_sites(&[source(), peer()]).is_empty());
        let mut conflicting = EndpointSites::default();
        for dx in [-0.75 * ANCHOR_AGREEMENT_MM, 0.75 * ANCHOR_AGREEMENT_MM] {
            conflicting.record(
                (0, 10),
                1,
                (7, 5, Point3::new(station.x + dx, 0.0, 0.0), true, false),
            );
        }
        assert!(conflicting
            .plane_refit_sites(&[source(), peer()])
            .values()
            .all(BTreeMap::is_empty));
    }
}
