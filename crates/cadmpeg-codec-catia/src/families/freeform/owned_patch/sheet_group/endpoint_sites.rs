// SPDX-License-Identifier: Apache-2.0
//! Corroborate the model-space vertex independently of the lifted edge ends.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::math::Point3;
use cadmpeg_ir::units::COINCIDENCE_TOLERANCE;

use super::super::{curve_point, midpoint_of_ends, Patch, GAP_MM};
use super::face_passes::{keep_agreeing_point, one_point, ANCHOR_AGREEMENT_MM};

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

    pub(super) fn boundary_refit_sites(
        &self,
        patches: &[Patch],
    ) -> BTreeMap<usize, BTreeMap<usize, Point3>> {
        use cadmpeg_ir::geometry::SolvedSurfaceGeometry;

        // Two consecutive trims can split one generator at different
        // parameters on adjacent charts. Accept a split on the cylinder
        // only when the same two edges meet on both faces.
        let mut splits = BTreeMap::new();
        let mut spline_splits = BTreeMap::new();
        let mut disputed = BTreeMap::<_, Vec<_>>::new();
        for patch in patches {
            if !matches!(
                patch.surface,
                SolvedSurfaceGeometry::Plane(_) | SolvedSurfaceGeometry::Nurbs(_)
            ) {
                continue;
            }
            for ring in patch.rings() {
                for (a, b) in ring.iter().zip(ring.iter().cycle().skip(1)) {
                    for (id, point) in a.vertices {
                        if b.vertices
                            .iter()
                            .any(|&(v, p)| v == id && point.distance(p) <= GAP_MM)
                        {
                            let key = (patch.body, id, [a.edge.min(b.edge), a.edge.max(b.edge)]);
                            cadmpeg_core::collections::insert_agreeing(
                                if matches!(patch.surface, SolvedSurfaceGeometry::Plane(_)) {
                                    &mut splits
                                } else {
                                    &mut spline_splits
                                },
                                key,
                                point,
                                |a, b| a.distance(*b) <= ANCHOR_AGREEMENT_MM,
                            );
                        }
                    }
                }
            }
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

        let axial = |side: &super::super::Use| {
            crate::nurbs::straight_pcurve_ends(&side.pcurve, side.curve.full_knot_endpoints())
                .is_some_and(|[[u, a], [v, b]]| u == v && a != b)
        };
        let mut witnesses = BTreeMap::<usize, BTreeMap<usize, Option<Point3>>>::new();
        for patch in patches {
            if matches!(patch.surface, SolvedSurfaceGeometry::Cylinder(_)) {
                for ring in patch.rings() {
                    for (a, b) in ring.iter().zip(ring.iter().cycle().skip(1)) {
                        for (id, pt) in a.vertices {
                            let key = (patch.body, id, [a.edge.min(b.edge), a.edge.max(b.edge)]);
                            let source = splits.get(&key).or_else(|| {
                                let source = spline_splits.get(&key)?;
                                let point = (*source)?;
                                // A split inside the tolerance of another corner
                                // cannot distinguish the two ends of a short edge.
                                [a, b]
                                    .iter()
                                    .all(|side| {
                                        axial(side)
                                            && side.vertices.iter().all(|&(v, p)| {
                                                v == id || point.distance(p) > COINCIDENCE_TOLERANCE
                                            })
                                    })
                                    .then_some(source)
                            });
                            let Some(&Some(point)) = source else {
                                continue;
                            };
                            if pt.distance(point) > GAP_MM
                                && b.vertices.iter().any(|&(v, _)| v == id)
                            {
                                keep_agreeing_point(
                                    witnesses.entry(patch.face).or_default(),
                                    id,
                                    point,
                                );
                            }
                        }
                    }
                }
            }
            for side in &patch.sides {
                for (vertex, point) in side.vertices {
                    let Some(sites) = disputed.get(&((patch.body, vertex), side.edge)) else {
                        continue;
                    };
                    for site in sites.iter().filter(|site| {
                        site.face != patch.face && site.point.distance(point) <= ANCHOR_AGREEMENT_MM
                    }) {
                        let known = witnesses.entry(site.face).or_default();
                        keep_agreeing_point(known, vertex, site.point);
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

    /// The cylinder can retain the trim station where the spherical chart
    /// instead gives the intersection of two extended curves.
    fn circle_corners(
        &self,
        patches: &[Patch],
    ) -> BTreeMap<((usize, usize), usize), Option<Point3>> {
        use cadmpeg_ir::geometry::{pcurve::PcurveGeometry, SolvedSurfaceGeometry};
        let mut circles = BTreeMap::new();
        for patch in patches {
            let SolvedSurfaceGeometry::Sphere(sphere) = &patch.surface else {
                continue;
            };
            for side in &patch.sides {
                if matches!(side.pcurve, PcurveGeometry::SphericalGreatCircle(_)) {
                    circles.insert((patch.body, side.edge), sphere);
                }
            }
        }
        let mut corners = BTreeMap::new();
        for patch in patches {
            if !matches!(patch.surface, SolvedSurfaceGeometry::Cylinder(_)) {
                continue;
            }
            for side in &patch.sides {
                let Some(sphere) = circles.get(&(patch.body, side.edge)) else {
                    continue;
                };
                for (vertex, point) in side.vertices {
                    let key = (patch.body, vertex);
                    let Some(sites) = self.by_vertex.get(&key) else {
                        continue;
                    };
                    if (point.distance(sphere.center().get()) - sphere.radius().get()).abs()
                        <= GAP_MM
                        && sites.iter().any(|s| {
                            s.face == patch.face
                                && s.edge == side.edge
                                && s.point.distance(point) <= SAME_STATION_MM
                        })
                    {
                        cadmpeg_core::collections::insert_agreeing(
                            &mut corners,
                            key,
                            point,
                            |a, b| a.distance(*b) <= SAME_STATION_MM,
                        );
                    }
                }
            }
        }
        corners
    }

    /// At a fillet junction the two trims on the plane can meet at a
    /// different point from the trim between the cylinder and the fillet.
    /// Prefer a center supported by every nearby reading. Otherwise require
    /// both nonplanar faces to corroborate their common edge station.
    fn transverse_corners(
        &self,
        patches: &[Patch],
    ) -> BTreeMap<((usize, usize), usize), Option<Point3>> {
        use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
        let cylinders = patches
            .iter()
            .filter(|p| matches!(p.surface, SolvedSurfaceGeometry::Cylinder(_)))
            .map(|p| p.face)
            .collect::<BTreeSet<_>>();
        let rolling = patches
            .iter()
            .filter(|p| {
                matches!(
                    p.surface_fit,
                    Some(super::super::SheetSurfaceFit::RollingBall { .. })
                )
            })
            .map(|p| p.face)
            .collect::<BTreeSet<_>>();
        let mut corners = BTreeMap::new();
        for patch in patches {
            let SolvedSurfaceGeometry::Plane(plane) = &patch.surface else {
                continue;
            };
            let boundary = patch.sides.iter().map(|s| s.edge).collect::<BTreeSet<_>>();
            for (vertex, pt) in patch.sides.iter().flat_map(|s| s.vertices) {
                let key = (patch.body, vertex);
                let Some(sites) = self.by_vertex.get(&key) else {
                    continue;
                };
                let sites = sites
                    .iter()
                    .filter(|s| s.point.distance(pt) <= COINCIDENCE_TOLERANCE)
                    .collect::<Vec<_>>();
                // Restrict the pairwise check to simple junctions of at most
                // four incident faces, with two trim ends per face.
                if sites.iter().any(|s| s.primary) || sites.len() > 8 {
                    continue;
                }
                if sites.len() >= 4
                    && sites.iter().any(|s| rolling.contains(&s.face))
                    && sites.iter().any(|s| cylinders.contains(&s.face))
                    && sites
                        .iter()
                        .any(|s| sites.iter().any(|t| s.point.distance(t.point) > GAP_MM))
                {
                    let points = sites.iter().map(|s| s.point).collect::<Vec<_>>();
                    if let Some(center) = midpoint_of_ends(&points) {
                        if plane.project(center).1.abs() <= GAP_MM {
                            cadmpeg_core::collections::insert_agreeing(
                                &mut corners,
                                key,
                                center,
                                |a, b| a.distance(*b) <= SAME_STATION_MM,
                            );
                            continue;
                        }
                    }
                }
                for site in sites.iter().filter(|s| !boundary.contains(&s.edge)) {
                    let point = site.point;
                    if point.distance(pt) <= GAP_MM
                        || point.distance(pt) > MAX_ENDPOINT_GAP_MM
                        || plane.project(point).1.abs() > GAP_MM
                    {
                        continue;
                    }
                    if sites.iter().any(|s| {
                        s.edge == site.edge
                            && s.face != site.face
                            && cylinders.contains(&s.face)
                            && rolling.contains(&site.face)
                            && s.point.distance(point) <= SAME_STATION_MM
                    }) {
                        cadmpeg_core::collections::insert_agreeing(
                            &mut corners,
                            key,
                            point,
                            |a, b| a.distance(*b) <= SAME_STATION_MM,
                        );
                    }
                }
            }
        }
        corners
    }

    pub(super) fn resolve(self, patches: &mut [Patch]) {
        let circles = self.circle_corners(patches);
        let transverse = self.transverse_corners(patches);
        let mut corners = BTreeMap::new();
        let mut anchors = BTreeMap::new();
        let mut affine_anchors = BTreeMap::<_, (Point3, Vec<Point3>)>::new();
        let mut boundary_anchors = BTreeMap::<_, (Point3, Vec<Point3>)>::new();
        for (key, sites) in self.by_vertex {
            if let Some(point) = corroborate(&sites) {
                anchors.insert(key, point);
            } else if let Some(point) = paired_station(&sites)
                .or_else(|| circles.get(&key).copied().flatten())
                .or_else(|| transverse.get(&key).copied().flatten())
            {
                corners.insert(key, point);
            } else if let Some(point) = corroborate_affine(&sites) {
                affine_anchors.insert(key, (point, Vec::new()));
            } else if let Some(point) = boundary_station(&sites) {
                boundary_anchors.insert(key, (point, Vec::new()));
            }
        }
        let mut disputed = BTreeSet::new();
        for patch in &*patches {
            for side in &patch.sides {
                let parameters = side.curve.full_knot_endpoints();
                for (&(vertex, point), parameter) in side.vertices.iter().zip(parameters) {
                    let key = (patch.body, vertex);
                    if let Some(corner) = corners.get(&key) {
                        if transverse.contains_key(&key) {
                            disputed.insert(key);
                        }
                        let gap = corner.distance(point);
                        if gap > COINCIDENCE_TOLERANCE
                            || curve_point(&side.curve, parameter)
                                .is_none_or(|end| corner.distance(end) > COINCIDENCE_TOLERANCE)
                        {
                            corners.remove(&key);
                        } else if gap > GAP_MM {
                            disputed.insert(key);
                        }
                    }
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
        for (key, point) in corners {
            boundary_resolved.insert(key);
            anchors.insert(key, point);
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

/// Two primary stations on distinct edges agree at the corner. A second
/// face must independently locate the same point on one of those edges.
fn paired_station(sites: &[Site]) -> Option<Point3> {
    let primary = sites.iter().filter(|s| s.primary);
    let first = primary.clone().next()?;
    let point = one_point(primary.clone().map(|s| s.point), SAME_STATION_MM)?;
    if !primary
        .clone()
        .any(|s| s.face == first.face && s.edge != first.edge)
    {
        return None;
    }
    sites
        .iter()
        .any(|s| {
            s.face != first.face
                && !s.primary
                && s.point.distance(point) <= ANCHOR_AGREEMENT_MM
                && primary
                    .clone()
                    .any(|t| t.face == first.face && t.edge == s.edge)
        })
        .then_some(point)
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
    let primary = sites.iter().filter(|site| site.primary);
    one_point(primary.map(|site| site.point), SAME_STATION_MM)
}

fn fit_boundary_vertex(point: Point3, ends: &[Point3]) -> Option<Point3> {
    if ends.iter().all(|end| end.distance(point) <= GAP_MM) {
        return None;
    }
    midpoint_of_ends(&[&[point], ends].concat())
}

fn corroborate(sites: &[Site]) -> Option<Point3> {
    let corroborated = |site: &&Site| {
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
        dual_primary || (same_edge && another_edge)
    };
    let primary = sites.iter().filter(|site| site.primary);
    one_point(
        primary.filter(corroborated).map(|site| site.point),
        ANCHOR_AGREEMENT_MM,
    )
}

fn corroborate_affine(sites: &[Site]) -> Option<Point3> {
    let corroborated = |site: &&Site| {
        let matching = sites
            .iter()
            .filter(|other| other.affine && other.point.distance(site.point) <= SAME_STATION_MM)
            .collect::<Vec<_>>();
        let confirmed = |site: &Site| {
            matching
                .iter()
                .any(|other| other.edge == site.edge && other.face != site.face)
        };
        confirmed(site)
            && matching
                .iter()
                .any(|other| other.edge != site.edge && confirmed(other))
    };
    let affine = sites.iter().filter(|site| site.affine);
    one_point(
        affine.filter(corroborated).map(|site| site.point),
        ANCHOR_AGREEMENT_MM,
    )
}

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
    fn a_paired_station_needs_two_edges_and_an_independent_face() {
        let origin = Point3::new(0., 0., 0.);
        let site = Site {
            face: 1,
            edge: 7,
            point: origin,
            primary: true,
            affine: false,
        };
        let other = Site { edge: 8, ..site };
        let peer = Site {
            face: 2,
            primary: false,
            ..site
        };
        assert!(paired_station(&[site, other, peer]).is_some());
        assert!(paired_station(&[site, site, peer]).is_none());
        assert!(paired_station(&[site, other, Site { face: 1, ..peer }]).is_none());
        assert!(paired_station(&[site, other, Site { edge: 9, ..peer }]).is_none());
        let far = Point3::new(GAP_MM, 0., 0.);
        assert!(paired_station(&[site, other, Site { point: far, ..peer }]).is_none());
        assert!(paired_station(&[
            site,
            Site {
                point: far,
                ..other
            },
            peer
        ])
        .is_none());
    }

    fn patch(face: usize, body: (usize, usize), edge: usize, point: Point3) -> Patch {
        use super::super::super::{line_pcurve, Use};
        use cadmpeg_ir::geometry::{
            analytic::PlaneSurface, nurbs::NurbsCurve, SolvedSurfaceGeometry,
        };
        use cadmpeg_ir::math::Vector3;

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
    }

    #[test]
    fn plane_refit_requires_an_independent_body_local_shared_edge_witness() {
        let origin = Point3::new(0.0, 0.0, 0.0);
        let station = Point3::new(0.003, 0.0, 0.0);
        let source = || patch(1, (0, 10), 5, origin);
        let peer = || patch(2, (0, 10), 5, station);
        let mut sites = EndpointSites::default();
        sites.record((0, 10), 1, (7, 5, station, true, false));
        assert!(sites
            .boundary_refit_sites(std::slice::from_ref(&source()))
            .is_empty());
        assert_eq!(
            sites.boundary_refit_sites(&[source(), peer()]),
            BTreeMap::from([(1, BTreeMap::from([(7, station)]))])
        );
        for unrelated in [
            patch(2, (0, 20), 5, station),
            patch(2, (0, 10), 6, station),
            patch(1, (0, 10), 5, station),
            patch(2, (0, 10), 5, Point3::new(0.02, 0.0, 0.0)),
        ] {
            assert!(sites
                .boundary_refit_sites(&[source(), unrelated])
                .is_empty());
        }
        let mut nonprimary = EndpointSites::default();
        nonprimary.record((0, 10), 1, (7, 5, station, false, false));
        assert!(nonprimary
            .boundary_refit_sites(&[source(), peer()])
            .is_empty());
        let mut conflicting = EndpointSites::default();
        for dx in [-0.75 * ANCHOR_AGREEMENT_MM, 0.75 * ANCHOR_AGREEMENT_MM] {
            conflicting.record(
                (0, 10),
                1,
                (7, 5, Point3::new(station.x + dx, 0.0, 0.0), true, false),
            );
        }
        assert!(conflicting
            .boundary_refit_sites(&[source(), peer()])
            .values()
            .all(BTreeMap::is_empty));
    }
    #[test]
    fn split_generator_requires_the_same_two_body_local_edges() {
        use cadmpeg_ir::geometry::nurbs::{NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};
        use cadmpeg_ir::geometry::{analytic::CylinderSurface, SolvedSurfaceGeometry};
        use cadmpeg_ir::math::Vector3;
        let mut plane = patch(1, (0, 10), 1, Point3::new(0., 0., 0.));
        let mut other = patch(1, (0, 10), 2, Point3::new(1., 0., 0.))
            .sides
            .remove(0);
        other.vertices[0].0 = 8;
        other.vertices[1].0 = 9;
        plane.sides.push(other);
        let mut patches = [plane, patch(2, (0, 10), 1, Point3::new(0., 0., 0.))];
        let mut cylinder = patches[0].clone();
        cylinder.face = patches[1].face;
        cylinder.surface = SolvedSurfaceGeometry::Cylinder(
            CylinderSurface::try_new(
                Point3::new(0., 0., 1.),
                Vector3::new(1., 0., 0.),
                Vector3::new(0., 0., 1.),
                1.,
            )
            .expect("cylinder"),
        );
        let (vertex, target) = patches[0].sides[0].vertices[1];
        for (v, pt) in cylinder.sides.iter_mut().flat_map(|s| &mut s.vertices) {
            if *v == vertex {
                pt.x += 0.25;
            }
        }
        patches[1] = cylinder;
        let sites = EndpointSites::default();
        assert_eq!(
            sites.boundary_refit_sites(&patches)[&patches[1].face][&vertex],
            target
        );
        let axis = || NurbsSurfaceAxis::new(1, vec![0., 0., 1., 1.], false);
        let poles = [0., 1.].map(|x| vec![Point3::new(x, 0., 0.), Point3::new(x, 1., 0.)]);
        let spline = NurbsSurface::from_lanes(
            axis(),
            axis(),
            NurbsSurfaceLanes::new(poles.into(), None),
            false,
        )
        .expect("spline");
        patches[0].surface = SolvedSurfaceGeometry::Nurbs(spline);
        assert!(sites.boundary_refit_sites(&patches).is_empty());
        for side in &mut patches[1].sides {
            side.pcurve = super::super::super::line_pcurve([0., 1.], [[0., 0.], [0., 1.]])
                .expect("generator");
        }
        assert_eq!(
            sites.boundary_refit_sites(&patches)[&patches[1].face][&vertex],
            target
        );
        let outer = patches[1].sides[0].vertices[0].1;
        patches[1].sides[0].vertices[0].1 = target;
        assert!(sites.boundary_refit_sites(&patches).is_empty());
        patches[1].sides[0].vertices[0].1 = outer;
        patches[0].body.1 += 1;
        assert!(sites.boundary_refit_sites(&patches).is_empty());
        patches[0].body.1 -= 1;
        patches[1].sides[0].edge = usize::MAX;
        assert!(sites.boundary_refit_sites(&patches).is_empty());
    }
    #[test]
    fn fillet_corner_uses_a_common_center_and_respects_primary_stations() {
        use cadmpeg_ir::geometry::{analytic::CylinderSurface, SolvedSurfaceGeometry};
        use cadmpeg_ir::math::Vector3;
        let body = (1, 2);
        let origin = Point3::new(0., 0., 0.);
        let plane = patch(1, body, 10, origin);
        let mut cylinder = patch(2, body, 11, origin);
        cylinder.surface = SolvedSurfaceGeometry::Cylinder(
            CylinderSurface::try_new(
                Point3::new(0., 0., 1.),
                Vector3::new(1., 0., 0.),
                Vector3::new(0., 0., 1.),
                1.,
            )
            .expect("cylinder"),
        );
        let mut fillet = patch(3, body, 11, origin);
        fillet.surface_fit = Some(super::super::super::SheetSurfaceFit::RollingBall {
            max_rail_shift_mm: 0.,
        });
        let patches = [plane, cylinder, fillet];
        let key = (body, 7);
        let mut sites = EndpointSites::default();
        for (face, edge, x) in [(1, 10, 0.), (2, 10, 0.), (2, 11, 0.0016), (3, 11, 0.0016)] {
            sites.record(body, face, (7, edge, Point3::new(x, 0., 0.), false, false));
        }
        let center = sites.transverse_corners(&patches)[&key].expect("common center");
        assert!((center.x - 0.0008).abs() < 1.0e-12);
        sites.record(body, 1, (7, 10, origin, true, false));
        assert!(!sites.transverse_corners(&patches).contains_key(&key));
    }
}
