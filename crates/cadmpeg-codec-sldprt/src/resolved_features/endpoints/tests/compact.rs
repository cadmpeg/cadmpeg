//! Compact and current-generation curve endpoint tests.

use crate::records::{SketchInputEntity, SketchInputKind, SketchInputLink, SketchRelationKind};
use crate::resolved_features::endpoints::output_curve_endpoint_markers;
use crate::test_support::sketch_records::lane_marker;
use std::collections::HashMap;

/// A lane marker at offset zero that stores `links`.
fn linked_marker(
    id: &str,
    kind: SketchInputKind,
    object_index: Option<u32>,
    coordinates_m: Option<[f64; 2]>,
    links: Vec<SketchInputLink>,
) -> SketchInputEntity {
    let mut marker = lane_marker(id, "feature", 0, 0, kind, coordinates_m)
        .with_test_identity(object_index, None);
    marker.links = crate::records::SketchInputLinks::new(0, links);
    marker
}

fn link(local_id: u16, to: &SketchInputEntity) -> SketchInputLink {
    SketchInputLink {
        local_id,
        entity_ref: to.id().to_string(),
    }
}

/// Three points on the u axis, then a line whose one stored link reaches the
/// second point.
fn one_ended_line() -> [SketchInputEntity; 4] {
    let point = |id, object_index, u| {
        linked_marker(
            id,
            SketchInputKind::Point,
            Some(object_index),
            Some([u, 0.0]),
            Vec::new(),
        )
    };
    let first = point("first", 1, 0.0);
    let second = point("second", 2, 1.0);
    let third = point("third", 3, 2.0);
    let line = linked_marker(
        "line",
        SketchInputKind::LineOrCircle,
        Some(4),
        None,
        vec![link(2, &second)],
    );
    [first, second, third, line]
}

/// A radius relation under the object index of `line` that links `other` and
/// `second`.
fn radius_relation(
    id: &str,
    line: &SketchInputEntity,
    other: &SketchInputEntity,
    second: &SketchInputEntity,
) -> SketchInputEntity {
    linked_marker(
        id,
        SketchInputKind::Relation(SketchRelationKind::Radius),
        line.object_index(),
        None,
        vec![link(1, other), link(2, second)],
    )
}

fn output_endpoints<'a>(
    line: &'a SketchInputEntity,
    markers: &[&'a SketchInputEntity],
) -> Vec<&'a str> {
    let markers_by_id = markers
        .iter()
        .map(|&marker| (marker.id(), marker))
        .collect::<HashMap<_, _>>();
    output_curve_endpoint_markers(&[], line, &markers_by_id, markers)
        .into_iter()
        .map(crate::records::SketchInputEntity::id)
        .collect()
}

#[test]
fn one_ended_line_uses_its_same_index_radius_relation_pair() {
    let [first, second, third, line] = one_ended_line();
    let radius = radius_relation("radius", &line, &first, &second);
    let markers = [&first, &second, &third, &line, &radius];

    assert_eq!(output_endpoints(&line, &markers), ["first", "second"]);

    let competing = radius_relation("competing", &line, &third, &second);
    let markers = [&first, &second, &third, &line, &radius, &competing];
    assert_ne!(output_endpoints(&line, &markers).len(), 2);
}
