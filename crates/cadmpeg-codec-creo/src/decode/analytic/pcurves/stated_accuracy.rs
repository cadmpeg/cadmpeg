// SPDX-License-Identifier: Apache-2.0
//! Vertices whose stored chart ends agree only within the stated accuracy.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroU32;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::PositiveReal;

use super::{
    canonicalized_pcurve_endpoints, directed_pcurve_points, map_pcurve_paths,
    topology_ignored_surface_ids, ModelSurfaceIndex,
};
use crate::container::ContainerScan;
use crate::curve::CurveTopologyRow;
use crate::decode::analytic::stored_samples::EPS_STORED_SAMPLE;
use crate::decode::source_carriers::SourceUnitCarriers;

/// One stored path of a curve on one incident surface, from the start of its
/// first half-edge to the start of its second half-edge.
pub(in crate::decode::analytic) struct ChartPath {
    vertices: [u32; 2],
    points: [Point3; 2],
}

pub(in crate::decode::analytic) fn chart_paths(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
    ir: &CadIr,
    rows: &[&CurveTopologyRow],
    edge_start_vertices: &BTreeMap<u32, [NonZeroU32; 2]>,
    source_carriers: &SourceUnitCarriers,
) -> Result<Vec<ChartPath>, CodecError> {
    let ignored = topology_ignored_surface_ids(scan, source_carriers);
    let surfaces = ModelSurfaceIndex::new(&ir.geometry.surfaces);
    let rows: BTreeMap<u32, &CurveTopologyRow> = rows.iter().map(|row| (row.id, *row)).collect();
    let single = scan.curves.pcurves.iter().map(|pcurve| {
        let endpoints = canonicalized_pcurve_endpoints(
            scan,
            pcurve.faces,
            pcurve.face_0_endpoints,
            pcurve.face_1_endpoints,
        );
        (pcurve.curve_id, pcurve.faces, endpoints)
    });
    let sampled = scan
        .curves
        .two_chart_pcurves
        .iter()
        .filter(|pcurve| {
            !scan
                .curves
                .angular_two_chart_curve_ids
                .contains(&pcurve.curve_id)
                || scan
                    .curves
                    .legacy_compatible_angular_curve_ids
                    .contains(&pcurve.curve_id)
        })
        .filter_map(|pcurve| {
            let (first, last) = (pcurve.samples.first()?, pcurve.samples.last()?);
            Some((
                pcurve.curve_id,
                pcurve.faces.map(NonZeroU32::new),
                [0, 1].map(|side| [first[side], last[side]]),
            ))
        });
    let mut paths = Vec::new();
    for (curve_id, faces, endpoints) in single.chain(sampled) {
        let (Some(row), Some(vertices)) = (rows.get(&curve_id), edge_start_vertices.get(&curve_id))
        else {
            continue;
        };
        if scan.surfaces.withholds_curve_charts(curve_id) {
            continue;
        }
        let active = faces
            .into_iter()
            .zip(endpoints)
            .filter(|(face, _)| face.is_some_and(|face| !ignored.contains(&face.get())));
        for path in map_pcurve_paths(ctx, &surfaces, active, source_carriers)?.mapped {
            if let Some(points) = directed_pcurve_points(row.directions, path.endpoints) {
                paths.push(ChartPath {
                    vertices: vertices.map(NonZeroU32::get),
                    points: points.map(Point3::from),
                });
            }
        }
    }
    Ok(paths)
}

/// The image that is nearest to all other images of one vertex, where every
/// image is within `accuracy` of every other image.
///
/// The second value is the largest distance from that image to another image.
fn agreed_point(images: &[Point3], accuracy: f64) -> Option<(Point3, f64)> {
    (images.len() > 1).then_some(())?;
    let agreed = images
        .iter()
        .map(|point| {
            let gap = images
                .iter()
                .map(|other| point.distance(*other))
                .fold(0.0, f64::max);
            (*point, gap)
        })
        .min_by(|(_, first), (_, second)| first.total_cmp(second))?;
    let mut rest = images;
    while let Some((first, tail)) = rest.split_first() {
        if !tail
            .iter()
            .all(|second| first.distance(*second) <= accuracy)
        {
            return None;
        }
        rest = tail;
    }
    Some(agreed)
}

fn unsolved_vertex_points(
    paths: &[ChartPath],
    solved: &BTreeMap<u32, [f64; 3]>,
    accuracy: f64,
) -> BTreeMap<u32, (Point3, f64)> {
    let mut images = BTreeMap::<u32, Vec<Point3>>::new();
    let mut refused = BTreeSet::new();
    for path in paths {
        let contradicts_solved_end =
            path.vertices
                .into_iter()
                .zip(path.points)
                .any(|(vertex, point)| {
                    solved
                        .get(&vertex)
                        .is_some_and(|known| point.distance(Point3::from(*known)) > accuracy)
                });
        if contradicts_solved_end {
            refused.extend(path.vertices);
        }
        for (vertex, point) in path.vertices.into_iter().zip(path.points) {
            images.entry(vertex).or_default().push(point);
        }
    }
    let candidates: BTreeMap<_, _> = images
        .iter()
        .filter(|(vertex, _)| !refused.contains(vertex))
        .filter_map(|(vertex, images)| Some((*vertex, agreed_point(images, accuracy)?)))
        .collect();
    for path in paths {
        let [first, second] = path.vertices;
        if first == second {
            continue;
        }
        let endpoint = |vertex, image| {
            if let Some(point) = solved.get(&vertex) {
                let point = Point3::from(*point);
                let spread = images
                    .get(&vertex)?
                    .iter()
                    .map(|image| point.distance(*image))
                    .fold(0.0, f64::max);
                Some((point, spread))
            } else {
                Some(candidates.get(&vertex).copied().unwrap_or((image, 0.0)))
            }
        };
        if let (Some((a, gap_a)), Some((b, gap_b))) = (
            endpoint(first, path.points[0]),
            endpoint(second, path.points[1]),
        ) {
            if a.distance(b) <= gap_a + gap_b {
                refused.extend(path.vertices);
            }
        }
    }
    candidates
        .into_iter()
        .filter(|(vertex, _)| !solved.contains_key(vertex) && !refused.contains(vertex))
        .collect()
}

/// The vertices that have a stored image farther than `accuracy` from their
/// entry in `points`.
fn refuted_vertices(
    paths: &[ChartPath],
    points: &BTreeMap<u32, [f64; 3]>,
    accuracy: f64,
) -> BTreeSet<u32> {
    paths
        .iter()
        .flat_map(|path| path.vertices.into_iter().zip(path.points))
        .filter(|(vertex, image)| {
            points
                .get(vertex)
                .is_some_and(|point| image.distance(Point3::from(*point)) > accuracy)
        })
        .map(|(vertex, _)| vertex)
        .collect()
}

/// Settles the vertices that the exact evidence leaves open or places away
/// from their stored chart ends.
///
/// A stated accuracy first opens each vertex of `solved` that one of its own
/// stored chart ends refutes. An open vertex then takes its `apart` solution,
/// which ignores the contradictory evidence of adjacent vertices, where every
/// stored chart end of the vertex confirms it. Each other open vertex takes the
/// place on which all its stored chart ends agree within the stated accuracy.
/// Returns the largest distance from each of these last vertices to its images.
pub(in crate::decode::analytic) fn settle_vertices(
    paths: &[ChartPath],
    accuracy: Option<PositiveReal>,
    mut apart: BTreeMap<u32, [f64; 3]>,
    solved: &mut BTreeMap<u32, [f64; 3]>,
) -> BTreeMap<u32, f64> {
    if let Some(accuracy) = accuracy {
        for vertex in refuted_vertices(paths, solved, accuracy.get()) {
            solved.remove(&vertex);
        }
    }
    let imaged: BTreeSet<u32> = paths.iter().flat_map(|path| path.vertices).collect();
    let confirming = accuracy.map_or(EPS_STORED_SAMPLE, PositiveReal::get);
    let refuted = refuted_vertices(paths, &apart, confirming);
    apart.retain(|vertex, _| {
        !solved.contains_key(vertex) && imaged.contains(vertex) && !refuted.contains(vertex)
    });
    solved.extend(apart);
    let Some(accuracy) = accuracy else {
        return BTreeMap::new();
    };
    let mut spreads = BTreeMap::new();
    for (vertex, (point, spread)) in unsolved_vertex_points(paths, solved, accuracy.get()) {
        solved.insert(vertex, point.into());
        spreads.insert(vertex, spread);
    }
    spreads
}

#[cfg(test)]
mod tests {
    use super::{settle_vertices, unsolved_vertex_points, ChartPath};
    use cadmpeg_ir::math::Point3;
    use cadmpeg_ir::scalar::PositiveReal;
    use std::collections::BTreeMap;

    const ACCURACY: f64 = 0.25;

    fn path(vertices: [u32; 2], from: f64, to: f64) -> ChartPath {
        ChartPath {
            vertices,
            points: [from, to].map(|x| Point3::new(x, 0.0, 0.0)),
        }
    }

    fn placed(paths: &[ChartPath], solved: &[(u32, f64)]) -> BTreeMap<u32, (f64, f64)> {
        let solved = solved.iter().map(|(id, x)| (*id, [*x, 0.0, 0.0])).collect();
        unsolved_vertex_points(paths, &solved, ACCURACY)
            .into_iter()
            .map(|(vertex, (point, gap))| (vertex, (point.x, gap)))
            .collect()
    }

    #[test]
    fn chart_ends_within_the_stated_accuracy_place_their_nearest_common_image() {
        let paths = [
            path([1, 2], 0.0, 5.0),
            path([1, 2], 0.125, 5.0),
            path([3, 1], 9.0, 0.1875),
        ];
        assert_eq!(
            placed(&paths, &[(2, 5.0)]),
            BTreeMap::from([(1, (0.125, 0.125))])
        );
    }

    #[test]
    fn chart_ends_outside_the_stated_accuracy_place_no_vertex() {
        let at = |x| [path([1, 2], 0.0, 5.0), path([1, 3], x, 9.0)];
        assert_eq!(placed(&at(0.25), &[]).len(), 1);
        assert!(placed(&at(0.2501), &[]).is_empty());
        let chained = [
            path([1, 2], 0.0, 5.0),
            path([1, 3], 0.2, 9.0),
            path([1, 4], 0.4, 7.0),
        ];
        assert!(placed(&chained, &[]).is_empty());
    }

    #[test]
    fn one_image_or_a_contradicted_far_end_places_no_vertex() {
        assert!(placed(&[path([1, 2], 0.0, 5.0)], &[]).is_empty());
        let paths = [path([1, 2], 0.0, 5.0), path([1, 3], 0.1, 9.0)];
        assert_eq!(placed(&paths, &[(2, 5.1)]).len(), 1);
        assert!(placed(&paths, &[(2, 6.0)]).is_empty());
    }

    #[test]
    fn distinct_images_place_an_edge_shorter_than_the_accuracy() {
        let paths = [
            path([1, 2], 0.0, 0.2),
            path([1, 3], 0.0, 9.0),
            path([2, 4], 0.2, 9.0),
        ];
        assert_eq!(
            placed(&paths, &[]),
            BTreeMap::from([(1, (0.0, 0.0)), (2, (0.2, 0.0))])
        );
    }

    #[test]
    fn overlapping_endpoint_spreads_keep_a_short_edge_open() {
        let paths = [path([1, 2], 0.0, 0.2), path([1, 2], 0.15, 0.1)];
        assert!(placed(&paths, &[]).is_empty());
    }

    #[test]
    fn only_stored_images_confirm_a_solution_beside_a_contradicted_vertex() {
        let paths = [
            path([1, 2], 0.0, 5.0),
            path([1, 3], 0.1, 9.0),
            path([3, 2], 9.0, 6.0),
        ];
        let apart = || {
            [(1, 0.0), (2, 5.0), (3, 9.0), (4, 7.0)]
                .map(|(vertex, x)| (vertex, [x, 0.0, 0.0]))
                .into()
        };
        let known = [9.125, 0.0, 0.0];
        let at = |accuracy| {
            let mut solved = BTreeMap::from([(3, known)]);
            let spreads = settle_vertices(&paths, accuracy, apart(), &mut solved);
            assert!(spreads.is_empty());
            solved
        };
        assert_eq!(
            at(PositiveReal::new(ACCURACY)),
            BTreeMap::from([(1, [0.0; 3]), (3, known)])
        );
        assert_eq!(at(None), BTreeMap::from([(3, known)]));
    }

    #[test]
    fn stored_images_open_a_solution_outside_the_stated_accuracy() {
        let settled = |paths: &[ChartPath], accuracy| {
            let mut solved = BTreeMap::from([(1, [1.0, 0.0, 0.0]), (2, [5.0, 0.0, 0.0])]);
            let apart = solved.clone();
            let spreads = settle_vertices(paths, accuracy, apart, &mut solved);
            (solved.get(&1).map(|point| point[0]), spreads)
        };
        let meeting = |x| [path([1, 2], x, 5.0), path([1, 2], x, 5.0)];
        let accuracy = PositiveReal::new(ACCURACY);
        assert_eq!(
            settled(&meeting(1.25), accuracy),
            (Some(1.0), BTreeMap::new())
        );
        assert_eq!(
            settled(&meeting(1.5), accuracy),
            (Some(1.5), BTreeMap::from([(1, 0.0)]))
        );
        assert_eq!(settled(&meeting(1.5), None), (Some(1.0), BTreeMap::new()));
        let apart = [path([1, 2], 1.0, 5.0), path([1, 2], 1.5, 5.0)];
        assert_eq!(settled(&apart, accuracy), (None, BTreeMap::new()));
    }
}
