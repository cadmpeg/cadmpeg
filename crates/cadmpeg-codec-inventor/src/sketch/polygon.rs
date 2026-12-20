// SPDX-License-Identifier: Apache-2.0
//! Regular-polygon records whose stored sides already close.
//!
//! A polygon record names a center point. Polygon relations name that record
//! and pair either two sides or two vertices. When those vertices are one
//! regular polygon about the center and the sketch stores a line on every
//! side, the side lines are the polygon and a relation between two of them is
//! equal length. A relation between two of the vertices adds nothing: the
//! sides already meet at those points. Any other polygon record stays native.

use std::collections::{HashMap, HashSet};

use cadmpeg_ir::scalar::FiniteReal;

use super::{
    constraint_maps_supported, construction_carrier_conflict, degenerate_line,
    rounded_degenerate_line, PmDcSketchConstraint, PmDcSketchConstraintKind, PmDcSketchEntity,
    PmDcSketchEntityKind, SketchInventory,
};

/// Kernel linear tolerance, in internal centimetres. Central-angle steps
/// compare as arc length at the circumradius against the same bound.
const TOLERANCE_CM: f64 = 1e-6;

/// Polygon records and relations that the regular-boundary rule admits.
pub(crate) struct EstablishedPolygons<'a> {
    /// Polygon entity records whose sides are stored lines.
    pub(crate) entities: HashSet<(&'a str, u32)>,
    /// Line-to-line relations that transfer as equal length.
    pub(crate) line_relations: HashSet<(&'a str, u32)>,
    /// Vertex-to-vertex relations that add no constraint.
    pub(crate) point_relations: HashSet<(&'a str, u32)>,
}

pub(crate) fn classify(inventory: &SketchInventory) -> EstablishedPolygons<'_> {
    let mut established = EstablishedPolygons {
        entities: HashSet::new(),
        line_relations: HashSet::new(),
        point_relations: HashSet::new(),
    };
    let entities = inventory
        .entities
        .iter()
        .map(|entity| {
            (
                (
                    entity.identity.segment_token.as_str(),
                    entity.identity.record_ordinal,
                ),
                entity,
            )
        })
        .collect::<HashMap<_, _>>();
    let unusable = inventory
        .entities
        .iter()
        .filter(|entity| {
            let point = |token: &str, index: u32| finite_point(token, index, &entities);
            construction_carrier_conflict(entity, point)
                || degenerate_line(entity, point)
                || rounded_degenerate_line(entity, point)
        })
        .map(|entity| {
            (
                entity.identity.segment_token.as_str(),
                entity.identity.record_ordinal,
            )
        })
        .collect::<HashSet<_>>();
    for entity in &inventory.entities {
        let PmDcSketchEntityKind::Polygon { reference, .. } = entity.kind else {
            continue;
        };
        let Some(center) =
            point_position(entity.identity.segment_token.as_str(), reference, &entities)
        else {
            continue;
        };
        let Some(entity_index) = entity.identity.record_ordinal.checked_add(1) else {
            continue;
        };
        let relations = inventory
            .constraints
            .iter()
            .filter(|constraint| names_polygon(constraint, entity_index))
            .collect::<Vec<_>>();
        if relations.is_empty()
            || relations.iter().any(|constraint| {
                !constraint_maps_supported(constraint) || !same_reference(constraint, reference)
            })
        {
            continue;
        }
        let Some(boundary) =
            regular_sides(inventory, entity, center, &relations, &entities, &unusable)
        else {
            continue;
        };
        let mut line_relations = HashSet::new();
        let mut point_relations = HashSet::new();
        let mut foreign = false;
        for constraint in &relations {
            let PmDcSketchConstraintKind::PolygonRelation { first, second, .. } = constraint.kind
            else {
                foreign = true;
                break;
            };
            let token = constraint.identity.segment_token.as_str();
            let key = (token, constraint.identity.record_ordinal);
            match (
                operand_line(token, first, &boundary, &entities),
                operand_line(token, second, &boundary, &entities),
                operand_vertex(token, first, &boundary, &entities),
                operand_vertex(token, second, &boundary, &entities),
            ) {
                (Some(left), Some(right), _, _) if left != right => {
                    line_relations.insert(key);
                }
                (_, _, Some(left), Some(right)) if left != right => {
                    point_relations.insert(key);
                }
                _ => foreign = true,
            }
        }
        if foreign {
            continue;
        }
        established.entities.insert((
            entity.identity.segment_token.as_str(),
            entity.identity.record_ordinal,
        ));
        established.line_relations.extend(line_relations);
        established.point_relations.extend(point_relations);
    }
    established
}

/// Whether a transferred sketch lists `ordinal` as a member.
pub(crate) fn listed_on_closed_sketch(
    inventory: &SketchInventory,
    closed: &HashSet<(&str, u32)>,
    token: &str,
    ordinal: u32,
) -> bool {
    let Some(index) = ordinal.checked_add(1) else {
        return false;
    };
    inventory.sketches.iter().any(|sketch| {
        sketch.identity.segment_token.as_str() == token
            && closed.contains(&(
                sketch.identity.segment_token.as_str(),
                sketch.identity.record_ordinal,
            ))
            && sketch
                .entities
                .references()
                .iter()
                .any(|reference| reference.index() == index)
    })
}

struct Side {
    ordinal: u32,
    ends: [[f64; 2]; 2],
}

struct Boundary {
    vertices: Vec<[f64; 2]>,
    lines: HashSet<u32>,
}

fn regular_sides(
    inventory: &SketchInventory,
    polygon: &PmDcSketchEntity,
    center: [f64; 2],
    relations: &[&PmDcSketchConstraint],
    entities: &HashMap<(&str, u32), &PmDcSketchEntity>,
    unusable: &HashSet<(&str, u32)>,
) -> Option<Boundary> {
    let token = polygon.identity.segment_token.as_str();
    let sketch = polygon.sketch.index();
    let mut vertices = Vec::new();
    for constraint in relations {
        let PmDcSketchConstraintKind::PolygonRelation { first, second, .. } = constraint.kind
        else {
            return None;
        };
        for reference in [first, second] {
            if let Some(position) = point_position(token, reference, entities) {
                if !vertices.iter().any(|kept| near(*kept, position)) {
                    vertices.push(position);
                }
            }
        }
    }
    if vertices.len() < 3 {
        return None;
    }
    let radii = vertices
        .iter()
        .map(|vertex| distance(*vertex, center))
        .collect::<Vec<_>>();
    if span(&radii) > TOLERANCE_CM || radii.iter().any(|radius| *radius <= TOLERANCE_CM) {
        return None;
    }
    let mut order = (0..vertices.len()).collect::<Vec<_>>();
    order.sort_by(|&left, &right| {
        angle(vertices[left], center)
            .partial_cmp(&angle(vertices[right], center))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let ordered = order
        .iter()
        .map(|index| vertices[*index])
        .collect::<Vec<_>>();
    let count = ordered.len();
    // Angles compare as arc length at the circumradius.
    let radius = radii[0];
    let mut edges = Vec::with_capacity(count);
    let mut steps = Vec::with_capacity(count);
    let sides = u32::try_from(count).ok()?;
    let turn = std::f64::consts::TAU / f64::from(sides);
    for index in 0..count {
        edges.push(distance(ordered[index], ordered[(index + 1) % count]));
        let mut step = angle(ordered[(index + 1) % count], center) - angle(ordered[index], center);
        if step <= 0.0 {
            step += std::f64::consts::TAU;
        }
        if (step - turn).abs() * radius > TOLERANCE_CM {
            return None;
        }
        steps.push(step);
    }
    if span(&edges) > TOLERANCE_CM || span(&steps) * radius > TOLERANCE_CM {
        return None;
    }
    let mut lines = Vec::new();
    for entity in entities.values() {
        if entity.identity.segment_token.as_str() != token || entity.sketch.index() != sketch {
            continue;
        }
        if unusable.contains(&(token, entity.identity.record_ordinal)) {
            continue;
        }
        let Some(index) = entity.identity.record_ordinal.checked_add(1) else {
            continue;
        };
        if !sketch_lists(inventory, token, sketch, index) {
            continue;
        }
        let PmDcSketchEntityKind::Line {
            points,
            origin,
            direction,
            ..
        } = &entity.kind
        else {
            continue;
        };
        let [start, end, ..] = points.references() else {
            continue;
        };
        let (Some(start), Some(end)) = (
            point_position(token, *start, entities),
            point_position(token, *end, entities),
        ) else {
            continue;
        };
        if !super::line_carrier_matches(
            origin.map(FiniteReal::get),
            direction.map(FiniteReal::get),
            start,
            end,
        ) {
            continue;
        }
        lines.push(Side {
            ordinal: entity.identity.record_ordinal,
            ends: [start, end],
        });
    }
    let mut used = HashSet::new();
    for index in 0..count {
        let start = ordered[index];
        let end = ordered[(index + 1) % count];
        let side = lines.iter().find(|side| {
            !used.contains(&side.ordinal)
                && ((near(side.ends[0], start) && near(side.ends[1], end))
                    || (near(side.ends[0], end) && near(side.ends[1], start)))
        })?;
        used.insert(side.ordinal);
    }
    Some(Boundary {
        vertices: ordered,
        lines: used,
    })
}

fn sketch_lists(
    inventory: &SketchInventory,
    token: &str,
    sketch_index: u32,
    entity_index: u32,
) -> bool {
    inventory.sketches.iter().any(|sketch| {
        sketch.identity.segment_token.as_str() == token
            && sketch.identity.record_ordinal.checked_add(1) == Some(sketch_index)
            && sketch
                .entities
                .references()
                .iter()
                .any(|reference| reference.index() == entity_index)
    })
}

fn names_polygon(constraint: &PmDcSketchConstraint, entity_index: u32) -> bool {
    let PmDcSketchConstraintKind::PolygonRelation { polygon, .. } = constraint.kind else {
        return false;
    };
    polygon[0].index() == entity_index && polygon[1].index() == entity_index
}

fn same_reference(constraint: &PmDcSketchConstraint, center: crate::pmdc::PmDcReference) -> bool {
    let PmDcSketchConstraintKind::PolygonRelation { reference, .. } = constraint.kind else {
        return false;
    };
    reference == center
}

fn operand_line(
    token: &str,
    reference: crate::pmdc::PmDcReference,
    boundary: &Boundary,
    entities: &HashMap<(&str, u32), &PmDcSketchEntity>,
) -> Option<u32> {
    let ordinal = reference.record_ordinal()?;
    let entity = entities.get(&(token, ordinal))?;
    if !matches!(entity.kind, PmDcSketchEntityKind::Line { .. })
        || !boundary.lines.contains(&ordinal)
    {
        return None;
    }
    Some(ordinal)
}

fn operand_vertex(
    token: &str,
    reference: crate::pmdc::PmDcReference,
    boundary: &Boundary,
    entities: &HashMap<(&str, u32), &PmDcSketchEntity>,
) -> Option<u32> {
    let ordinal = reference.record_ordinal()?;
    let position = point_position(token, reference, entities)?;
    boundary
        .vertices
        .iter()
        .any(|vertex| near(*vertex, position))
        .then_some(ordinal)
}

fn finite_point(
    token: &str,
    index: u32,
    entities: &HashMap<(&str, u32), &PmDcSketchEntity>,
) -> Option<[FiniteReal; 2]> {
    let entity = entities.get(&(token, index.checked_sub(1)?))?;
    let PmDcSketchEntityKind::Point { position, .. } = entity.kind else {
        return None;
    };
    Some(position)
}

fn point_position(
    token: &str,
    reference: crate::pmdc::PmDcReference,
    entities: &HashMap<(&str, u32), &PmDcSketchEntity>,
) -> Option<[f64; 2]> {
    finite_point(token, reference.index(), entities).map(|position| position.map(FiniteReal::get))
}

fn distance(start: [f64; 2], end: [f64; 2]) -> f64 {
    let dx = start[0] - end[0];
    let dy = start[1] - end[1];
    dx.hypot(dy)
}

fn near(left: [f64; 2], right: [f64; 2]) -> bool {
    distance(left, right) <= TOLERANCE_CM
}

fn angle(point: [f64; 2], center: [f64; 2]) -> f64 {
    (point[1] - center[1]).atan2(point[0] - center[0])
}

fn span(values: &[f64]) -> f64 {
    let mut low = f64::INFINITY;
    let mut high = f64::NEG_INFINITY;
    for value in values {
        low = low.min(*value);
        high = high.max(*value);
    }
    high - low
}
