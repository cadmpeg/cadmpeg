// SPDX-License-Identifier: Apache-2.0
//! Section carrier intersection, trim vertices, and coordinate reconciliation.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::axis::SectionAxis;

use std::collections::{BTreeMap, BTreeSet};

use crate::decode::section::SectionGeometry;
use crate::feature::corner::{corner, Carrier};

use super::geometry::{
    resolved_section_segment_geometry_with_missing_line, saved_section_arc_carrier,
    saved_section_arc_record, saved_section_missing_line_geometry,
};
use super::radii::{
    section_arc_carrier, section_segment_intersection_carrier_with_missing_line, trim_segment_id,
};
use super::skamp::section_line_entity_fixed_coordinate_with_unique_rows;

const EPS_SKETCH_INTERSECTION_GEOMETRY: f64 = 1.0e-9;
const EPS_SKETCH_INTERSECTION_EXACT_GEOMETRY: f64 = 1.0e-12;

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
    let has_complete_trim_entities = definition.trim_entities.as_ref().is_some_and(
        crate::feature::definitions::FeatureTrimEntityTable::has_complete_bucket_frame,
    );
    let has_unique_trim_entities = definition
        .trim_entities
        .as_ref()
        .is_some_and(crate::feature::definitions::FeatureTrimEntityTable::has_unique_external_ids);
    let vertices = || {
        definition
            .trim_vertices
            .iter()
            .flat_map(|table| &table.rows)
    };
    let mut duplicate_vertex_ids =
        cadmpeg_core::decode::repeated_keys(vertices().map(|vertex| vertex.vertex_id));
    let mut coordinate_candidates = Vec::new();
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
        let Some(arc) = saved_section_arc_record(definition, segment) else {
            continue;
        };
        for (vertex, endpoint) in trim.vertices.into_iter().zip(arc.endpoints) {
            let [Some(u), Some(v), _] = endpoint else {
                continue;
            };
            let candidate = [u, v];
            if carrier.holds(candidate) {
                coordinate_candidates.push((vertex, candidate));
            }
        }
    }
    let mut incident = BTreeMap::<u32, Vec<u32>>::new();
    let mut trim_entity_incident = BTreeMap::<u32, Vec<u32>>::new();
    let mut trim_entity_segments = BTreeMap::<u32, Option<u32>>::new();
    for entity in definition
        .trim_entities
        .iter()
        .flat_map(|table| &table.rows)
    {
        let external_id = if has_complete_trim_entities {
            trim_segment_id(definition, entity)
        } else if has_unique_trim_entities {
            segments
                .unique_segment(entity.external_id)
                .map(|segment| segment.external_id)
        } else {
            None
        };
        trim_entity_segments
            .entry(entity.external_id)
            .and_modify(|entry| *entry = None)
            .or_insert(external_id);
        let Some(external_id) = external_id else {
            continue;
        };
        for vertex in entity.vertices {
            if has_complete_trim_entities {
                incident.entry(vertex).or_default().push(external_id);
            }
            trim_entity_incident
                .entry(vertex)
                .or_default()
                .push(external_id);
        }
    }
    let explicit_incident = definition.trim_vertices.as_ref().map(|table| {
        let mut result = BTreeMap::<u32, Vec<u32>>::new();
        for vertex in &table.rows {
            let mut resolved = Vec::new();
            for entity_id in &vertex.entities {
                let external_id = match trim_entity_segments.get(entity_id) {
                    Some(&entry) => entry,
                    None => segments
                        .unique_segment(*entity_id)
                        .map(|segment| segment.external_id),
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
        let has_trim_entities = definition.trim_entities.is_some();
        for (vertex, entities) in explicit {
            if entities.len() < 2 || entities.windows(2).any(|pair| pair[0] == pair[1]) {
                continue;
            }
            if has_trim_entities {
                let mut derived = trim_entity_incident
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
                let contradicted = entities.iter().any(|id| {
                    let Some(segment) = segments.unique_segment(*id) else {
                        return false;
                    };
                    if !matches!(
                        segment.kind,
                        crate::feature::definitions::FeatureSegmentKind::Arc(_)
                    ) {
                        return false;
                    }
                    let Some(center) = segment.center_id.and_then(|id| points.get(&id)) else {
                        return false;
                    };
                    let Some(radius) = segment.radius_ref.and_then(|key| radii.get(&key).copied())
                    else {
                        let mut first: Option<f64> = None;
                        for point_id in segment.point_ids() {
                            let Some(endpoint) = points.get(&point_id) else {
                                continue;
                            };
                            let endpoint_radius =
                                (endpoint[0] - center[0]).hypot(endpoint[1] - center[1]);
                            if !endpoint_radius.is_finite()
                                || endpoint_radius <= EPS_SKETCH_INTERSECTION_EXACT_GEOMETRY
                            {
                                return true;
                            }
                            if let Some(first_radius) = first {
                                let scale = first_radius.max(endpoint_radius).max(1.0);
                                if (endpoint_radius - first_radius).abs()
                                    > EPS_SKETCH_INTERSECTION_GEOMETRY * scale
                                {
                                    return true;
                                }
                            } else {
                                first = Some(endpoint_radius);
                            }
                        }
                        return false;
                    };
                    let distance = (coordinate[0] - center[0]).hypot(coordinate[1] - center[1]);
                    let scale = radius.abs().max(distance).max(1.0);
                    (radius - distance).abs() > EPS_SKETCH_INTERSECTION_GEOMETRY * scale
                });
                if contradicted {
                    duplicate_vertex_ids.insert(vertex);
                } else {
                    coordinate_candidates.push((vertex, *coordinate));
                    continue;
                }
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
            let opposite = if distances[0] <= EPS_SKETCH_INTERSECTION_GEOMETRY * scale
                && distances[1] > EPS_SKETCH_INTERSECTION_GEOMETRY * scale
            {
                1_usize
            } else if distances[1] <= EPS_SKETCH_INTERSECTION_GEOMETRY * scale
                && distances[0] > EPS_SKETCH_INTERSECTION_GEOMETRY * scale
            {
                0_usize
            } else {
                continue;
            };
            additions.push((trim.vertices[missing_index], stored[opposite]));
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
    } else if matches!(
        segment.kind,
        crate::feature::definitions::FeatureSegmentKind::Arc(_)
    ) && segment.arc_orientation != Some(0)
    {
        return None;
    } else if let Some(carrier) = section_arc_carrier(radii, points, segment)
        .or_else(|| saved_section_arc_carrier(definition, segment))
    {
        return carrier.arc(*start, *end);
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
    let base = section_point_in_model(transform, [point[0], point[1]]);
    std::array::from_fn(|axis| base[axis] + point[2] * transform.normal()[axis])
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
    fn trim_vertex_requires_exact_trim_entity_incidence() {
        let segment = |external_id, point_ids| crate::feature::definitions::FeatureSegment {
            construction: false,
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
            super::corner(&carriers).map(cadmpeg_ir::scalar::FinitePoint2::get)
        };
        assert_eq!(meet(&line, &reference), Some(Point2::new(1.0, 1.0)));
        assert_eq!(meet(&line, &arc), Some(Point2::new(2.0, 1.0)));
        assert_eq!(meet(&reference, &arc), None);
        let point = SectionGeometry::Point {
            position: cadmpeg_ir::scalar::FinitePoint2::new(Point2::new(0.0, 0.0))
                .expect("finite point"),
        };
        assert_eq!(meet(&line, &point), None);
    }

    #[test]
    fn resolved_trim_vertex_coordinates_covers_migrated_corner_cases() {
        use crate::feature::definitions::{
            FeatureSegment, FeatureSegmentKind, FeatureTrimEntity, FeatureTrimEntityTable,
            FeatureTrimVertex, FeatureTrimVertexTable, FeatureVariableRow, FeatureVariableTable,
            ScalarLane, TrimEntityKind, VariableType,
        };
        let segment = |kind, center_id, radius_ref, external_id| FeatureSegment {
            construction: false,
            kind,
            directions: [None; 3],
            center_id,
            arc_orientation: center_id.map(|_| 0),
            vertical_horizontal: None,
            radius_ref,
            radius2_ref: None,
            external_id,
            body: Vec::new(),
            offset: 0,
        };
        let solve =
            |segments: Vec<FeatureSegment>,
             points: BTreeMap<u32, [f64; 2]>,
             radius_rows: Vec<(u32, f64)>,
             entities: Vec<u32>,
             trim_entities: Option<FeatureTrimEntityTable>,
             order_table: Option<crate::feature::definitions::FeatureOrderTable>| {
                let variables = (!radius_rows.is_empty()).then(|| FeatureVariableTable {
                    rows_end: 0,
                    declared_count: u32::try_from(radius_rows.len()).expect("fits u32"),
                    entity_ref: None,
                    rows: radius_rows
                        .into_iter()
                        .map(|(key, value)| FeatureVariableRow {
                            variable_type: VariableType::Radius,
                            key,
                            value: ScalarLane::Value(value),
                            value_body: Vec::new(),
                            guess: ScalarLane::Undefined,
                            guess_body: Vec::new(),
                            known: None,
                            homogeneity: None,
                            uvar_id: None,
                            offset: 0,
                        })
                        .collect(),
                    offset: 0,
                });
                let definition = crate::feature::definitions::FeatureDefinition {
                    segments: Some(crate::test_support::segment_table(segments)),
                    variables,
                    trim_entities,
                    order_table,
                    trim_vertices: Some(FeatureTrimVertexTable {
                        declared_count: None,
                        entity_ref: None,
                        entry_ref: None,
                        buckets: Vec::new(),
                        rows: vec![FeatureTrimVertex {
                            vertex_id: 100,
                            entities,
                            offset: 0,
                        }],
                        offset: 0,
                    }),
                    ..blank_definition(1, None)
                };
                crate::decode::with_service_context(|ctx| {
                    let radii =
                        crate::decode::sketch::radii::resolved_section_radii(ctx, &definition)?;
                    Ok::<_, cadmpeg_core::CodecError>(resolved_trim_vertex_coordinates(
                        &definition,
                        &points,
                        &radii,
                    ))
                })
                .expect("resolve")
                .get(&100)
                .copied()
            };

        // Line + arc unique intersection, with stored radius, derived radius, and conflicting radius.
        let bounded_unique = vec![
            segment(FeatureSegmentKind::Line([1, 2]), None, None, 9),
            segment(FeatureSegmentKind::Arc([3, 4]), Some(5), Some(6), 10),
        ];
        let bounded_pts = BTreeMap::from([
            (1, [0.0, 0.0]),
            (2, [2.0, 0.0]),
            (3, [0.0, 1.0]),
            (4, [0.0, -1.0]),
            (5, [0.0, 0.0]),
        ]);
        assert_eq!(
            solve(
                bounded_unique.clone(),
                bounded_pts.clone(),
                vec![(6, 1.0)],
                vec![9, 10],
                None,
                None
            ),
            Some([1.0, 0.0])
        );
        // Incomplete segment table declared_count still resolves unique bounded corner.
        let mut incomplete_segments = crate::test_support::segment_table(bounded_unique.clone());
        incomplete_segments.declared_count = incomplete_segments
            .declared_count
            .checked_add(1)
            .expect("fits u32");
        let incomplete_definition = crate::feature::definitions::FeatureDefinition {
            segments: Some(incomplete_segments),
            variables: Some(FeatureVariableTable {
                rows_end: 0,
                declared_count: 1,
                entity_ref: None,
                rows: vec![FeatureVariableRow {
                    variable_type: VariableType::Radius,
                    key: 6,
                    value: ScalarLane::Value(1.0),
                    value_body: Vec::new(),
                    guess: ScalarLane::Undefined,
                    guess_body: Vec::new(),
                    known: None,
                    homogeneity: None,
                    uvar_id: None,
                    offset: 0,
                }],
                offset: 0,
            }),
            trim_vertices: Some(FeatureTrimVertexTable {
                declared_count: None,
                entity_ref: None,
                entry_ref: None,
                buckets: Vec::new(),
                rows: vec![FeatureTrimVertex {
                    vertex_id: 100,
                    entities: vec![9, 10],
                    offset: 0,
                }],
                offset: 0,
            }),
            ..blank_definition(1, None)
        };
        assert_eq!(
            crate::decode::with_service_context(|ctx| {
                let radii = crate::decode::sketch::radii::resolved_section_radii(
                    ctx,
                    &incomplete_definition,
                )?;
                Ok::<_, cadmpeg_core::CodecError>(resolved_trim_vertex_coordinates(
                    &incomplete_definition,
                    &bounded_pts,
                    &radii,
                ))
            })
            .expect("resolve incomplete")
            .get(&100)
            .copied(),
            Some([1.0, 0.0])
        );
        assert_eq!(
            solve(
                bounded_unique.clone(),
                bounded_pts.clone(),
                vec![],
                vec![9, 10],
                None,
                None
            ),
            Some([1.0, 0.0])
        );
        assert_eq!(
            solve(
                bounded_unique,
                bounded_pts,
                vec![(6, 2.0)],
                vec![9, 10],
                None,
                None
            ),
            None
        );

        // Secant line + arc is ambiguous.
        let secant = vec![
            segment(FeatureSegmentKind::Line([1, 2]), None, None, 9),
            segment(FeatureSegmentKind::Arc([3, 4]), Some(5), Some(6), 10),
        ];
        let secant_pts = BTreeMap::from([
            (1, [-2.0, 0.0]),
            (2, [2.0, 0.0]),
            (3, [0.0, 1.0]),
            (4, [0.0, -1.0]),
            (5, [0.0, 0.0]),
        ]);
        assert_eq!(
            solve(secant, secant_pts, vec![(6, 1.0)], vec![9, 10], None, None),
            None
        );

        // Tangent circles (exact and rounded).
        let tangent = vec![
            segment(FeatureSegmentKind::Arc([1, 2]), Some(5), Some(6), 9),
            segment(FeatureSegmentKind::Arc([3, 4]), Some(7), Some(8), 10),
        ];
        let tangent_pts = BTreeMap::from([
            (1, [1.0, 0.0]),
            (2, [-1.0, 0.0]),
            (3, [3.0, 0.0]),
            (4, [1.0, 0.0]),
            (5, [0.0, 0.0]),
            (7, [2.0, 0.0]),
        ]);
        assert_eq!(
            solve(
                tangent.clone(),
                tangent_pts.clone(),
                vec![(6, 1.0), (8, 1.0)],
                vec![9, 10],
                None,
                None
            ),
            Some([1.0, 0.0])
        );
        let mut rounded_pts = tangent_pts;
        rounded_pts.insert(7, [2.0 + 1.0e-10, 0.0]);
        let found = solve(
            tangent.clone(),
            rounded_pts,
            vec![(6, 1.0), (8, 1.0)],
            vec![9, 10],
            None,
            None,
        )
        .expect("rounded tangent circles");
        assert!((found[0] - 1.0).abs() <= 1.0e-10 && found[1] == 0.0);

        // Secant circles (two intersections) are ambiguous.
        let secant_circle_pts = BTreeMap::from([
            (1, [1.0, 0.0]),
            (2, [-1.0, 0.0]),
            (3, [1.0, 1.0]),
            (4, [1.0, -1.0]),
            (5, [0.0, 0.0]),
            (7, [1.0, 0.0]),
        ]);
        assert_eq!(
            solve(
                tangent,
                secant_circle_pts,
                vec![(6, 1.0), (8, 1.0)],
                vec![9, 10],
                None,
                None,
            ),
            None
        );

        // B:D01/creo-trim-vertex-corner-recovery#0: shared endpoint contradicting geometric intersection is poisoned.
        let contradicting = vec![
            segment(FeatureSegmentKind::Line([1, 2]), None, None, 9),
            segment(FeatureSegmentKind::Arc([2, 3]), Some(5), Some(6), 10),
        ];
        let contradicting_pts = BTreeMap::from([
            (1, [0.0, 0.0]),
            (2, [1.0, 0.0]),
            (3, [0.0, 1.0]),
            (5, [0.0, 0.0]),
        ]);
        assert_eq!(
            solve(
                contradicting,
                contradicting_pts,
                vec![(6, 5.0)],
                vec![9, 10],
                None,
                None
            ),
            None
        );

        // Arc with no stored radius whose endpoints disagree about radius poisons the shared point.
        let inconsistent_no_radius = vec![
            segment(FeatureSegmentKind::Line([1, 2]), None, None, 9),
            segment(FeatureSegmentKind::Arc([2, 3]), Some(5), None, 10),
        ];
        let inconsistent_pts = BTreeMap::from([
            (1, [0.0, 0.0]),
            (2, [1.0, 0.0]),
            (3, [0.0, 2.0]),
            (5, [0.0, 0.0]),
        ]);
        assert_eq!(
            solve(
                inconsistent_no_radius,
                inconsistent_pts,
                vec![],
                vec![9, 10],
                None,
                None,
            ),
            None
        );

        // Shared point with unresolved arc center is retained.
        for center_id in [None, Some(99)] {
            let segs = vec![
                segment(FeatureSegmentKind::Line([1, 2]), None, None, 9),
                segment(FeatureSegmentKind::Arc([2, 3]), center_id, Some(6), 10),
            ];
            let pts = BTreeMap::from([(1, [0.0, 0.0]), (2, [1.0, 0.0]), (3, [0.0, 1.0])]);
            assert_eq!(
                solve(segs, pts, vec![], vec![9, 10], None, None),
                Some([1.0, 0.0])
            );
        }

        // B:D01/creo-trim-vertex-corner-recovery#1: vertex.entities mapped via trim_entities + trim_segment_id.
        let mapped_segs = vec![
            segment(FeatureSegmentKind::Line([1, 2]), None, None, 42),
            segment(FeatureSegmentKind::Line([2, 3]), None, None, 43),
        ];
        let mapped_trim = FeatureTrimEntityTable {
            declared_count: None,
            entity_ref: None,
            entry_ref: None,
            buckets: Vec::new(),
            rows: vec![
                FeatureTrimEntity {
                    external_id: 42,
                    mode: None,
                    vertices: [100, 101],
                    kind: TrimEntityKind::Line,
                    offset: 0,
                },
                FeatureTrimEntity {
                    external_id: 202,
                    mode: None,
                    vertices: [100, 102],
                    kind: TrimEntityKind::Line,
                    offset: 0,
                },
            ],
            solved_external_ids: vec![42, 202],
            offset: 0,
        };
        let mapped_pts = BTreeMap::from([(1, [0.0, 0.0]), (2, [3.0, 4.0]), (3, [3.0, 8.0])]);
        assert_eq!(
            solve(
                mapped_segs,
                mapped_pts,
                vec![],
                vec![42, 202],
                Some(mapped_trim),
                None,
            ),
            Some([3.0, 4.0])
        );

        // Migrated from trim_tables.rs: shared point resolves only with unique segments.
        for ambiguous in [false, true] {
            let mut segs = vec![
                segment(FeatureSegmentKind::Line([52, 53]), None, None, 27),
                segment(FeatureSegmentKind::Line([53, 54]), None, None, 28),
            ];
            if ambiguous {
                segs.push(segment(FeatureSegmentKind::Line([55, 56]), None, None, 27));
            }
            let expected = (!ambiguous).then_some([6.25, -3.5]);
            assert_eq!(
                solve(
                    segs,
                    BTreeMap::from([(53, [6.25, -3.5])]),
                    vec![],
                    vec![27, 28],
                    None,
                    None,
                ),
                expected
            );
        }

        // Migrated from featdefs.rs: diagonal segments crossing at (1.0, 1.0).
        let diag_segs = vec![
            segment(FeatureSegmentKind::Line([7, 8]), None, None, 42),
            segment(FeatureSegmentKind::Line([9, 10]), None, None, 43),
        ];
        let diag_pts = BTreeMap::from([
            (7, [0.0, 0.0]),
            (8, [2.0, 2.0]),
            (9, [0.0, 2.0]),
            (10, [2.0, 0.0]),
        ]);
        assert_eq!(
            solve(diag_segs, diag_pts, vec![], vec![42, 43], None, None),
            Some([1.0, 1.0])
        );
    }

    #[test]
    fn resolved_trim_vertex_coordinates_keeps_consistent_vertices_with_incomplete_buckets() {
        use crate::feature::definitions::{
            FeatureSegment, FeatureSegmentKind, FeatureTrimBucket, FeatureTrimEntity,
            FeatureTrimEntityTable, FeatureTrimVertex, FeatureTrimVertexTable, TrimEntityKind,
        };
        let line = |external_id, point_ids| FeatureSegment {
            construction: false,
            kind: FeatureSegmentKind::Line(point_ids),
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
        let points = BTreeMap::from([
            (0, [0.0, 1.0]),
            (1, [-1.0, 0.0]),
            (2, [1.0, 0.0]),
            (3, [2.0, 0.0]),
        ]);
        let resolve = |trim_entities, trim_vertices| {
            let definition = crate::feature::definitions::FeatureDefinition {
                segments: Some(crate::test_support::segment_table(vec![
                    line(4, [0, 1]),
                    line(5, [1, 2]),
                    line(9, [2, 0]),
                    line(10, [2, 3]),
                ])),
                trim_entities: Some(trim_entities),
                trim_vertices: Some(trim_vertices),
                ..blank_definition(1, None)
            };
            crate::decode::with_service_context(|ctx| {
                let radii = crate::decode::sketch::radii::resolved_section_radii(ctx, &definition)?;
                Ok::<_, cadmpeg_core::CodecError>(resolved_trim_vertex_coordinates(
                    &definition,
                    &points,
                    &radii,
                ))
            })
            .expect("resolve")
        };
        let trim_rows = vec![
            FeatureTrimEntity {
                external_id: 4,
                mode: Some(0),
                vertices: [0, 1],
                kind: TrimEntityKind::Line,
                offset: 0,
            },
            FeatureTrimEntity {
                external_id: 5,
                mode: Some(0),
                vertices: [1, 2],
                kind: TrimEntityKind::Line,
                offset: 0,
            },
            FeatureTrimEntity {
                external_id: 9,
                mode: Some(0),
                vertices: [2, 0],
                kind: TrimEntityKind::Line,
                offset: 0,
            },
            FeatureTrimEntity {
                external_id: 10,
                mode: Some(0),
                vertices: [2, 3],
                kind: TrimEntityKind::Line,
                offset: 0,
            },
        ];
        // Both tables lack bucket frames (declared_count > 0, buckets empty).
        let unbucketed_te = FeatureTrimEntityTable {
            declared_count: Some(3),
            entity_ref: None,
            entry_ref: None,
            buckets: Vec::new(),
            rows: trim_rows.clone(),
            solved_external_ids: vec![4, 5, 9, 10],
            offset: 0,
        };
        let unbucketed_tv = FeatureTrimVertexTable {
            declared_count: Some(6),
            entity_ref: None,
            entry_ref: None,
            buckets: Vec::new(),
            rows: vec![
                FeatureTrimVertex {
                    vertex_id: 0,
                    entities: vec![4, 9],
                    offset: 0,
                },
                FeatureTrimVertex {
                    vertex_id: 99,
                    entities: vec![4, 10],
                    offset: 0,
                },
            ],
            offset: 0,
        };
        // Explicit vertex 0 matches trim_entities; vertex 99 disagrees; implicit vertex 1 is not synthesized.
        assert_eq!(
            resolve(unbucketed_te, unbucketed_tv),
            BTreeMap::from([(0, [0.0, 1.0])])
        );
        // Complete trim_vertices with an incomplete trim_entities bucket also keeps consistent vertex 0.
        let partial_bucket_te = FeatureTrimEntityTable {
            declared_count: Some(1),
            entity_ref: None,
            entry_ref: None,
            buckets: vec![FeatureTrimBucket {
                index: 0,
                declared_entry_count: 1,
                decoded_entry_count: Some(0),
                offset: 0,
            }],
            rows: trim_rows,
            solved_external_ids: vec![4, 5, 9, 10],
            offset: 0,
        };
        let complete_tv = FeatureTrimVertexTable {
            declared_count: Some(1),
            entity_ref: None,
            entry_ref: None,
            buckets: vec![FeatureTrimBucket {
                index: 0,
                declared_entry_count: 1,
                decoded_entry_count: Some(1),
                offset: 0,
            }],
            rows: vec![FeatureTrimVertex {
                vertex_id: 0,
                entities: vec![4, 9],
                offset: 0,
            }],
            offset: 0,
        };
        assert_eq!(
            resolve(partial_bucket_te, complete_tv),
            BTreeMap::from([(0, [0.0, 1.0])])
        );
    }

    #[test]
    fn resolved_trim_vertex_coordinates_keeps_tangent_common_endpoint_under_roundoff() {
        use crate::feature::definitions::{
            FeatureSegment, FeatureSegmentKind, FeatureTrimVertex, FeatureTrimVertexTable,
            FeatureVariableRow, FeatureVariableTable, ScalarLane, VariableType,
        };
        let shared = [-7.855_999_999_999_999, 8.306_000_000_000_001];
        let points = BTreeMap::from([
            (2, shared),
            (3, [-7.855_999_999_999_999, 4.806]),
            (5, [-7.106, 8.306_000_000_000_001]),
            (10, [-7.481, 8.306_000_000_000_001]),
        ]);
        let definition = crate::feature::definitions::FeatureDefinition {
            segments: Some(crate::test_support::segment_table(vec![
                FeatureSegment {
                    construction: false,
                    kind: FeatureSegmentKind::Line([2, 3]),
                    directions: [None; 3],
                    center_id: None,
                    arc_orientation: None,
                    vertical_horizontal: None,
                    radius_ref: None,
                    radius2_ref: None,
                    external_id: 22,
                    body: Vec::new(),
                    offset: 0,
                },
                FeatureSegment {
                    construction: false,
                    kind: FeatureSegmentKind::Arc([5, 2]),
                    directions: [None; 3],
                    center_id: Some(10),
                    arc_orientation: Some(0),
                    vertical_horizontal: None,
                    radius_ref: Some(2),
                    radius2_ref: None,
                    external_id: 32,
                    body: Vec::new(),
                    offset: 0,
                },
            ])),
            variables: Some(FeatureVariableTable {
                rows_end: 0,
                declared_count: 1,
                entity_ref: None,
                rows: vec![FeatureVariableRow {
                    variable_type: VariableType::Radius,
                    key: 2,
                    value: ScalarLane::Value(0.375),
                    value_body: Vec::new(),
                    guess: ScalarLane::Undefined,
                    guess_body: Vec::new(),
                    known: None,
                    homogeneity: None,
                    uvar_id: None,
                    offset: 0,
                }],
                offset: 0,
            }),
            trim_vertices: Some(FeatureTrimVertexTable {
                declared_count: None,
                entity_ref: None,
                entry_ref: None,
                buckets: Vec::new(),
                rows: vec![FeatureTrimVertex {
                    vertex_id: 2,
                    entities: vec![22, 32],
                    offset: 0,
                }],
                offset: 0,
            }),
            ..blank_definition(1, None)
        };
        let resolved = crate::decode::with_service_context(|ctx| {
            let radii = crate::decode::sketch::radii::resolved_section_radii(ctx, &definition)?;
            Ok::<_, cadmpeg_core::CodecError>(resolved_trim_vertex_coordinates(
                &definition,
                &points,
                &radii,
            ))
        })
        .expect("resolve");
        assert_eq!(resolved.get(&2).copied(), Some(shared));
    }
}
