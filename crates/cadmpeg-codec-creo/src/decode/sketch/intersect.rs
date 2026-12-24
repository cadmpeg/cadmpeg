// SPDX-License-Identifier: Apache-2.0
//! Section carrier intersection, trim vertices, and coordinate reconciliation.

use super::axis::SectionAxis;

use std::collections::{BTreeMap, BTreeSet};

use crate::decode::section::SectionGeometry;
use crate::feature::corner::{corner, Carrier};
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::Angle;

use super::geometry::{
    resolved_section_segment_geometry_with_missing_line, saved_section_arc_carrier,
    saved_section_arc_record, saved_section_missing_line_geometry,
};
use super::radii::{
    section_arc_carrier, section_segment_intersection_carrier_with_missing_line, trim_segment_id,
};
use super::skamp::section_line_entity_fixed_coordinate_with_unique_rows;

/// General reconstructed sketch-intersection geometry tolerance.
const EPS_SKETCH_INTERSECTION_GEOMETRY: f64 = 1.0e-9;
/// Exact-geometry threshold for sketch-intersection calculations.
const EPS_SKETCH_INTERSECTION_EXACT_GEOMETRY: f64 = 1.0e-12;

/// The carrier on which a segment of `geometry` can have a corner.
fn corner_carrier(geometry: &SectionGeometry) -> Option<Carrier> {
    match geometry {
        SectionGeometry::Line { start, end } => Some(Carrier::Segment([*start, *end])),
        SectionGeometry::ReferenceLine { origin, direction } => Some(Carrier::Line {
            origin: *origin,
            direction: **direction,
        }),
        SectionGeometry::Arc { center, radius, .. } => Some(Carrier::Circle {
            center: *center,
            radius: radius.get(),
        }),
        _ => None,
    }
}

pub(in crate::decode) fn resolved_trim_vertex_coordinates(
    definition: &crate::feature::definitions::FeatureDefinition,
    points: &BTreeMap<u32, [f64; 2]>,
    radii: &BTreeMap<u32, f64>,
) -> BTreeMap<u32, [f64; 2]> {
    let Some(segments) = &definition.segments else {
        return BTreeMap::new();
    };
    let missing_line = saved_section_missing_line_geometry(definition);
    let variable_points = match definition.variables.as_ref() {
        Some(variables) => variables.reconciled_points().points,
        None => BTreeMap::new(),
    };
    let mut seen_vertex_ids = BTreeSet::new();
    let mut duplicate_vertex_ids = BTreeSet::new();
    let mut coordinate_candidates = Vec::new();
    for vertex in definition
        .trim_vertices
        .iter()
        .filter(|table| table.has_complete_bucket_frame())
        .flat_map(|table| &table.rows)
    {
        if seen_vertex_ids.contains(&vertex.vertex_id) {
            duplicate_vertex_ids.insert(vertex.vertex_id);
        } else {
            seen_vertex_ids.insert(vertex.vertex_id);
        }
        if let Some(point) = vertex
            .section_coordinates
            .map(cadmpeg_ir::units::FinitePoint2::get)
        {
            coordinate_candidates.push((vertex.vertex_id, [point.u, point.v]));
        }
    }
    for trim in definition
        .trim_entities
        .iter()
        .flat_map(|table| &table.rows)
    {
        let Some(external_id) = trim_segment_id(definition, trim) else {
            continue;
        };
        let Some(segment) = segments.unique_segment(external_id) else {
            continue;
        };
        let Some(carrier) = saved_section_arc_carrier(definition, segment) else {
            continue;
        };
        let ([center_u, center_v], radius) = carrier.raw();
        let Some(arc) = saved_section_arc_record(definition, segment) else {
            continue;
        };
        for (vertex, endpoint) in trim.vertices.into_iter().zip(arc.endpoints) {
            let [Some(u), Some(v), _] = endpoint else {
                continue;
            };
            let candidate = [u, v];
            let candidate_radius = (u - center_u).hypot(v - center_v);
            let radial_scale = radius.max(candidate_radius);
            if !candidate_radius.is_finite()
                || (candidate_radius - radius).abs() / radial_scale
                    > EPS_SKETCH_INTERSECTION_GEOMETRY
            {
                continue;
            }
            coordinate_candidates.push((vertex, candidate));
        }
    }
    let mut incident = BTreeMap::<u32, Vec<u32>>::new();
    for entity in definition
        .trim_entities
        .iter()
        .flat_map(|table| &table.rows)
    {
        let Some(external_id) = trim_segment_id(definition, entity) else {
            continue;
        };
        for vertex in entity.vertices {
            let entities = incident.entry(vertex).or_default();
            entities.push(external_id);
        }
    }
    let explicit_incident = definition
        .trim_vertices
        .as_ref()
        .filter(|table| table.has_complete_bucket_frame())
        .map(|table| {
            let mut result = BTreeMap::<u32, Vec<u32>>::new();
            for vertex in &table.rows {
                let mut resolved = Vec::new();
                for entity_id in &vertex.entities {
                    let mut matches = definition
                        .trim_entities
                        .iter()
                        .flat_map(|table| &table.rows)
                        .filter(|entity| entity.external_id == *entity_id);
                    let external_id = match (matches.next(), matches.next()) {
                        (Some(entity), None) => trim_segment_id(definition, entity),
                        (None, None) => segments
                            .unique_segment(*entity_id)
                            .map(|segment| segment.external_id),
                        _ => None,
                    };
                    if let Some(external_id) = external_id {
                        resolved.push(external_id);
                    }
                }
                resolved.sort_unstable_by(Ord::cmp);
                if resolved.len() == vertex.entities.len() {
                    let entities = result.entry(vertex.vertex_id).or_default();
                    entities.extend(resolved);
                }
            }
            result
        });
    if let Some(explicit) = &explicit_incident {
        for (vertex, entities) in explicit {
            if entities.len() < 2 || entities.windows(2).any(|pair| pair[0] == pair[1]) {
                continue;
            }
            let mut derived = incident
                .get(vertex)
                .into_iter()
                .flatten()
                .copied()
                .collect::<Vec<_>>();
            derived.sort_unstable_by(Ord::cmp);
            derived.dedup();
            if derived != *entities {
                continue;
            }
            let copied = entities.clone();
            incident.insert(*vertex, copied);
        }
    }
    let mut unique_carrier_ids = BTreeSet::new();
    for external_id in incident.values().flatten() {
        unique_carrier_ids.insert(*external_id);
    }
    let mut intersection_carriers = BTreeMap::new();
    for external_id in unique_carrier_ids {
        let Some(segment) = segments.unique_segment(external_id) else {
            continue;
        };
        let Some(carrier) = section_segment_intersection_carrier_with_missing_line(
            definition,
            radii,
            points,
            segment,
            missing_line.as_ref(),
            &variable_points,
        )
        .as_ref()
        .and_then(corner_carrier) else {
            continue;
        };
        intersection_carriers.insert(external_id, carrier);
    }
    for (vertex, mut entities) in incident {
        entities.sort_unstable_by(Ord::cmp);
        if entities.len() < 2 || entities.windows(2).any(|pair| pair[0] == pair[1]) {
            continue;
        }
        if explicit_incident
            .as_ref()
            .is_some_and(|explicit| explicit.get(&vertex) != Some(&entities))
        {
            continue;
        }
        // A unique shared endpoint coordinate is a trim witness even when a
        // complete carrier cannot be evaluated from the remaining points.
        let mut common_point = None;
        let mut multiple_common_points = false;
        if let Some(first) = entities.iter().find_map(|id| segments.unique_segment(*id)) {
            for point_id in first.point_ids() {
                if entities
                    .iter()
                    .filter_map(|id| segments.unique_segment(*id))
                    .all(|segment| segment.point_ids().contains(&point_id))
                    && common_point != Some(point_id)
                {
                    if common_point.is_some() {
                        multiple_common_points = true;
                        break;
                    }
                    common_point = Some(point_id);
                }
            }
        }
        if let Some(point_id) = common_point.filter(|_| !multiple_common_points) {
            if let Some(coordinate) = points.get(&point_id) {
                coordinate_candidates.push((vertex, *coordinate));
            }
        }
        let mut carriers = Vec::new();
        let mut complete = true;
        for external_id in &entities {
            let Some(carrier) = intersection_carriers.get(external_id).copied() else {
                complete = false;
                break;
            };
            carriers.push(carrier);
        }
        if !complete {
            continue;
        }
        if let Some(coordinate) = corner(&carriers) {
            coordinate_candidates.push((vertex, [coordinate.u, coordinate.v]));
        }
    }
    let crate::feature::definitions::ReconciledPoints {
        points: mut coordinates,
        ambiguous: mut ambiguous_vertices,
    } = reconciled_section_coordinates(coordinate_candidates);
    for vertex in duplicate_vertex_ids {
        ambiguous_vertices.insert(vertex);
    }
    coordinates.retain(|vertex, _| !ambiguous_vertices.contains(vertex));
    loop {
        let mut additions = Vec::new();
        for trim in definition
            .trim_entities
            .iter()
            .flat_map(|table| &table.rows)
        {
            let Some(external_id) = trim_segment_id(definition, trim) else {
                continue;
            };
            let Some(segment) = segments.unique_segment(external_id) else {
                continue;
            };
            let Some(SectionGeometry::Line { start, end }) =
                resolved_section_segment_geometry_with_missing_line(
                    definition,
                    points,
                    segment,
                    missing_line.as_ref(),
                )
            else {
                continue;
            };
            let stored = [[start.u, start.v], [end.u, end.v]];
            let known = trim
                .vertices
                .map(|vertex| coordinates.get(&vertex).copied());
            let (known_point, missing_index) = match known {
                [Some(point), None] => (point, 1),
                [None, Some(point)] => (point, 0),
                _ => continue,
            };
            let distances =
                stored.map(|point| (point[0] - known_point[0]).hypot(point[1] - known_point[1]));
            let scale = stored
                .iter()
                .flatten()
                .map(|value| value.abs())
                .fold(1.0, f64::max);
            let matched = if distances[0] <= EPS_SKETCH_INTERSECTION_GEOMETRY * scale
                && distances[1] > EPS_SKETCH_INTERSECTION_GEOMETRY * scale
            {
                0
            } else if distances[1] <= EPS_SKETCH_INTERSECTION_GEOMETRY * scale
                && distances[0] > EPS_SKETCH_INTERSECTION_GEOMETRY * scale
            {
                1
            } else {
                continue;
            };
            additions.push((trim.vertices[missing_index], stored[1 - matched]));
        }
        let crate::feature::definitions::ReconciledPoints {
            points: additions,
            ambiguous: conflicts,
        } = reconciled_section_coordinates(additions);
        for vertex in conflicts {
            ambiguous_vertices.insert(vertex);
        }
        let mut changed = false;
        for (vertex, coordinate) in additions {
            if ambiguous_vertices.contains(&vertex) {
                continue;
            }
            if let std::collections::btree_map::Entry::Vacant(e) = coordinates.entry(vertex) {
                e.insert(coordinate);
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    coordinates
}

fn reconciled_section_coordinates(
    candidates: impl IntoIterator<Item = (u32, [f64; 2])>,
) -> crate::feature::definitions::ReconciledPoints<[f64; 2]> {
    let mut grouped = BTreeMap::<u32, Vec<[f64; 2]>>::new();
    for (vertex, coordinate) in candidates {
        let group = grouped.entry(vertex).or_default();
        group.push(coordinate);
    }
    let mut coordinates = BTreeMap::new();
    let mut ambiguous = BTreeSet::new();
    for (vertex, values) in grouped {
        let first = values[0];
        let scale = values
            .iter()
            .flatten()
            .map(|value| value.abs())
            .fold(1.0, f64::max);
        if values.iter().all(|candidate| {
            (candidate[0] - first[0]).hypot(candidate[1] - first[1])
                <= EPS_SKETCH_INTERSECTION_GEOMETRY * scale
        }) {
            coordinates.insert(vertex, first);
        } else {
            ambiguous.insert(vertex);
        }
    }
    crate::feature::definitions::ReconciledPoints {
        points: coordinates,
        ambiguous,
    }
}

pub(in crate::decode) fn trimmed_section_segment_geometry_with_missing_line(
    definition: &crate::feature::definitions::FeatureDefinition,
    points: &BTreeMap<u32, [f64; 2]>,
    radii: &BTreeMap<u32, f64>,
    trim_vertices: &BTreeMap<u32, [f64; 2]>,
    segment: &crate::feature::definitions::FeatureSegment,
    missing_line: Option<&(usize, SectionGeometry)>,
) -> Option<SectionGeometry> {
    let trim_entities = definition.trim_entities.as_ref()?;
    let trim = trim_entities
        .rows
        .iter()
        .find(|row| trim_segment_id(definition, row) == Some(segment.external_id))?;
    let start = trim_vertices.get(&trim.vertices[0])?;
    let end = trim_vertices.get(&trim.vertices[1])?;
    if let Some(SectionGeometry::Line {
        start: carrier_start,
        end: carrier_end,
    }) = resolved_section_segment_geometry_with_missing_line(
        definition,
        points,
        segment,
        missing_line,
    ) {
        let scale = [
            carrier_start.u,
            carrier_start.v,
            carrier_end.u,
            carrier_end.v,
            start[0],
            start[1],
            end[0],
            end[1],
        ]
        .into_iter()
        .map(f64::abs)
        .fold(1.0, f64::max);
        let direction = [
            carrier_end.u / scale - carrier_start.u / scale,
            carrier_end.v / scale - carrier_start.v / scale,
        ];
        let direction_norm = direction[0].hypot(direction[1]);
        if direction_norm <= EPS_SKETCH_INTERSECTION_EXACT_GEOMETRY
            || [start, end].into_iter().any(|point| {
                let offset = [
                    point[0] / scale - carrier_start.u / scale,
                    point[1] / scale - carrier_start.v / scale,
                ];
                (offset[0] * direction[1] - offset[1] * direction[0]).abs()
                    > EPS_SKETCH_INTERSECTION_GEOMETRY * direction_norm
            })
        {
            return None;
        }
    } else if let Some(carrier) = section_arc_carrier(radii, points, segment)
        .or_else(|| saved_section_arc_carrier(definition, segment))
    {
        let ([center_u, center_v], radius) = carrier.raw();
        let first = [start[0] - center_u, start[1] - center_v];
        let second = [end[0] - center_u, end[1] - center_v];
        let first_radius = first[0].hypot(first[1]);
        let second_radius = second[0].hypot(second[1]);
        let scale = radius.max(first_radius).max(second_radius);
        if !first_radius.is_finite()
            || !second_radius.is_finite()
            || (first_radius - radius).abs() / scale > EPS_SKETCH_INTERSECTION_GEOMETRY
            || (second_radius - radius).abs() / scale > EPS_SKETCH_INTERSECTION_GEOMETRY
        {
            return None;
        }
        let start_angle = second[1].atan2(second[0]);
        let mut end_angle = first[1].atan2(first[0]);
        while end_angle <= start_angle {
            end_angle += std::f64::consts::TAU;
        }
        let start_angle = Angle::new(start_angle)?;
        let end_angle = Angle::new(end_angle)?;
        return Some(SectionGeometry::Arc {
            center: carrier.center,
            radius: carrier.radius,
            start_angle,
            end_angle,
        });
    } else {
        let scale = start
            .iter()
            .chain(end)
            .map(|value| value.abs())
            .fold(1.0, f64::max);
        let orientation_matches = match section_line_entity_fixed_coordinate_with_unique_rows(
            definition,
            segment.external_id,
        ) {
            Some(SectionAxis::U) => {
                (start[0] - end[0]).abs() <= EPS_SKETCH_INTERSECTION_GEOMETRY * scale
            }
            Some(SectionAxis::V) => {
                (start[1] - end[1]).abs() <= EPS_SKETCH_INTERSECTION_GEOMETRY * scale
            }
            _ => false,
        };
        if !orientation_matches {
            return None;
        }
    }
    SectionGeometry::line(
        cadmpeg_ir::math::Point2::new(start[0], start[1]),
        cadmpeg_ir::math::Point2::new(end[0], end[1]),
    )
    .ok()
}

pub(in crate::decode) fn section_point_in_model(
    transform: &crate::placement::FeatureSectionTransform,
    point: [f64; 2],
) -> [f64; 3] {
    std::array::from_fn(|axis| {
        transform.origin()[axis]
            + point[0] * transform.u_axis()[axis]
            + point[1] * transform.v_axis()[axis]
    })
}

pub(in crate::decode) fn section_xyz_in_model(
    transform: &crate::placement::FeatureSectionTransform,
    point: [f64; 3],
) -> [f64; 3] {
    std::array::from_fn(|axis| {
        transform.origin()[axis]
            + point[0] * transform.u_axis()[axis]
            + point[1] * transform.v_axis()[axis]
            + point[2] * transform.normal()[axis]
    })
}

#[cfg(test)]
mod tests {
    use crate::test_support::blank_definition;
    mod trimmed_carriers;

    use super::{
        resolved_trim_vertex_coordinates, trimmed_section_segment_geometry_with_missing_line,
    };
    use crate::decode::section::SectionGeometry;
    use cadmpeg_ir::math::Point2;
    use std::collections::BTreeMap;

    #[test]
    fn sketch_coordinate_reconciliation_keeps_single_point() {
        let reconciled = super::reconciled_section_coordinates([(7, [2.0, 3.0])]);
        assert_eq!(reconciled.points.get(&7), Some(&[2.0, 3.0]));
        assert!(reconciled.ambiguous.is_empty());
    }

    #[test]
    fn trim_vertex_requires_exact_trim_entity_incidence() {
        let segment = |external_id, point_ids| crate::feature::definitions::FeatureSegment {
            kind: crate::feature::definitions::FeatureSegmentKind::Line(point_ids),
            directions: [None; 3],
            center_id: None,
            arc_orientation: None,
            vertical_horizontal: None,
            radius_ref: None,
            radius2_ref: None,
            external_id,
            body: Vec::new(),
            offset: 0,
        };
        let definition = crate::feature::definitions::FeatureDefinition {
            segments: Some(crate::test_support::segment_table(vec![
                segment(42, [1, 2]),
                segment(43, [3, 4]),
            ])),
            trim_entities: Some(crate::feature::definitions::FeatureTrimEntityTable {
                declared_count: None,
                entity_ref: None,
                entry_ref: None,
                buckets: Vec::new(),
                rows: vec![crate::feature::definitions::FeatureTrimEntity {
                    external_id: 42,
                    mode: None,
                    vertices: [1, 2],
                    kind: crate::feature::definitions::TrimEntityKind::Line,
                    offset: 0,
                }],
                solved_external_ids: vec![42],
                offset: 0,
            }),
            trim_vertices: Some(crate::feature::definitions::FeatureTrimVertexTable {
                declared_count: None,
                entity_ref: None,
                entry_ref: None,
                buckets: Vec::new(),
                rows: vec![crate::feature::definitions::FeatureTrimVertex {
                    vertex_id: 3,
                    entities: vec![42, 43],
                    section_coordinates: None,
                    offset: 0,
                }],
                offset: 0,
            }),
            ..blank_definition(1, None)
        };

        assert_eq!(
            crate::decode::with_service_context(|ctx| {
                let radii = crate::decode::sketch::radii::resolved_section_radii(ctx, &definition)?;
                Ok::<_, cadmpeg_core::CodecError>(resolved_trim_vertex_coordinates(
                    &definition,
                    &BTreeMap::from([
                        (1, [-1.0, 0.0]),
                        (2, [1.0, 0.0]),
                        (3, [0.0, -1.0]),
                        (4, [0.0, 1.0]),
                    ]),
                    &radii,
                ))
            })
            .expect("test section geometry"),
            BTreeMap::new()
        );

        let mut shared_point = definition.clone();
        shared_point.trim_vertices = None;
        shared_point
            .segments
            .as_mut()
            .expect("segments")
            .rows
            .edit_ordinary(|rows| {
                rows[1].kind = crate::feature::definitions::FeatureSegmentKind::Line([2, 3]);
            });
        shared_point
            .trim_entities
            .as_mut()
            .expect("trim entities")
            .rows
            .push(crate::feature::definitions::FeatureTrimEntity {
                external_id: 43,
                mode: None,
                vertices: [2, 3],
                kind: crate::feature::definitions::TrimEntityKind::Line,
                offset: 0,
            });
        assert_eq!(
            crate::decode::with_service_context(|ctx| {
                let radii =
                    crate::decode::sketch::radii::resolved_section_radii(ctx, &shared_point)?;
                Ok::<_, cadmpeg_core::CodecError>(resolved_trim_vertex_coordinates(
                    &shared_point,
                    &BTreeMap::from([(2, [0.0, 0.0])]),
                    &radii,
                ))
            })
            .expect("test section geometry"),
            BTreeMap::from([(2, [0.0, 0.0])])
        );
    }

    fn trimmed_geometry(
        definition: &crate::feature::definitions::FeatureDefinition,
        trim_vertices: &BTreeMap<u32, [f64; 2]>,
        segment: &crate::feature::definitions::FeatureSegment,
    ) -> Option<SectionGeometry> {
        crate::decode::with_service_context(|ctx| {
            let radii = crate::decode::sketch::radii::resolved_section_radii(ctx, definition)?;
            Ok::<_, cadmpeg_core::CodecError>(trimmed_section_segment_geometry_with_missing_line(
                definition,
                &BTreeMap::new(),
                &radii,
                trim_vertices,
                segment,
                None,
            ))
        })
        .expect("test section geometry")
    }

    #[test]
    fn incomplete_unique_trim_line_uses_stored_orientation() {
        let segment = crate::feature::definitions::FeatureSegment {
            vertical_horizontal: Some(1),
            ..crate::test_support::feature_segment(
                crate::feature::definitions::FeatureSegmentKind::Line([1, 2]),
                10,
                0,
            )
        };
        let definition = crate::test_support::trimmed_line_definition(2, &segment, [3, 4]);
        let trim_vertices = BTreeMap::from([(3, [0.0, 4.0]), (4, [7.0, 4.0])]);
        assert_eq!(
            trimmed_geometry(&definition, &trim_vertices, &segment),
            Some(
                SectionGeometry::line(Point2::new(0.0, 4.0), Point2::new(7.0, 4.0))
                    .expect("valid test fixture")
            )
        );

        let duplicate = crate::test_support::with_duplicate_segment(definition, segment);
        let first = duplicate
            .segments
            .as_ref()
            .expect("segments")
            .rows
            .ordinary()
            .next()
            .expect("ordinary segment");
        assert_eq!(trimmed_geometry(&duplicate, &trim_vertices, first), None);
    }

    #[test]
    fn lines_with_and_without_ends_and_arcs_carry_a_corner() {
        let line = SectionGeometry::line(Point2::new(0.5, 1.0), Point2::new(3.0, 1.0))
            .expect("line with distinct ends");
        let reference =
            SectionGeometry::reference_line(Point2::new(1.0, 0.0), Point2::new(0.0, 1.0))
                .expect("reference line");
        let arc = SectionGeometry::arc(
            Point2::new(0.0, 1.0),
            cadmpeg_ir::scalar::Length::new(2.0).expect("finite radius"),
            cadmpeg_ir::scalar::Angle::new(0.0).expect("finite angle"),
            cadmpeg_ir::scalar::Angle::new(1.0).expect("finite angle"),
        )
        .expect("arc with a positive radius");
        let meet = |first: &SectionGeometry, second: &SectionGeometry| {
            let carriers = [first, second]
                .into_iter()
                .filter_map(super::corner_carrier)
                .collect::<Vec<_>>();
            super::corner(&carriers).map(cadmpeg_ir::units::FinitePoint2::get)
        };
        assert_eq!(meet(&line, &reference), Some(Point2::new(1.0, 1.0)));
        assert_eq!(meet(&line, &arc), Some(Point2::new(2.0, 1.0)));
        assert_eq!(meet(&reference, &arc), None);
        let point = SectionGeometry::Point {
            position: cadmpeg_ir::units::FinitePoint2::new(Point2::new(0.0, 0.0))
                .expect("finite point"),
        };
        assert_eq!(meet(&line, &point), None);
    }
}
