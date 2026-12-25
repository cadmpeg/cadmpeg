//! Tests for the `typed_relations` module.

use super::super::markers::sketch_input_entities;
use super::super::{LEGACY_EXTENDED_SKETCH_MARKER, LEGACY_SKETCH_MARKER, SKETCH_MARKER};
use super::{
    consecutive_legacy_profile_line_endpoints, coordinate_centered_line_endpoints,
    current_coordinate_linked_line_endpoints, extended_wide_selected_axis_endpoints,
    legacy_point_roster_line_endpoint_markers, legacy_terminal_indexed_profile_line,
    one_based_point_roster_line_endpoint_markers, typed_marker_relation_definition,
};
use crate::design_read::relations::SketchConstraintDefinitionInput;
use crate::records::{SketchInputEntity, SketchInputKind, SketchInputLink};
use cadmpeg_test_support::bytes::set_fields;
use cadmpeg_test_support::ids::mint;
use std::collections::HashMap;

use crate::test_support::sketch_records::lane_marker;

#[test]
fn compact_legacy_coordinate_line_ends_at_the_following_marker_coordinate() {
    let mut payload = vec![0; 268 + LEGACY_SKETCH_MARKER.len()];
    for (offset, code, coordinate) in [(0, 1u32, [1.25_f64, -2.5]), (134, 0, [3.0_f64, 4.0])] {
        payload[offset..offset + LEGACY_SKETCH_MARKER.len()].copy_from_slice(LEGACY_SKETCH_MARKER);
        payload[offset + 5..offset + 13].fill(0xff);
        payload[offset + 13..offset + 17].copy_from_slice(&[0x00, 0x00, 0x80, 0xbf]);
        payload[offset + 17..offset + 21].copy_from_slice(&code.to_le_bytes());
        set_fields(&mut payload[offset..], "@23 04 00 02 00 u16:1 @56 1e 00");
        payload[offset + 58..offset + 66].copy_from_slice(&coordinate[0].to_le_bytes());
        payload[offset + 66..offset + 74].copy_from_slice(&coordinate[1].to_le_bytes());
    }
    payload[268..].copy_from_slice(LEGACY_SKETCH_MARKER);
    let mut entities = sketch_input_entities(&payload, "lane");
    entities.truncate(2);
    for entity in &mut entities {
        entity.feature_ref = Some("sketch".into());
    }
    let markers = entities.iter().collect::<Vec<_>>();

    assert_eq!(
        consecutive_legacy_profile_line_endpoints(&payload, &entities[0], &markers)
            .iter()
            .map(|marker| marker
                .coordinates_m
                .map(cadmpeg_ir::units::FiniteVector::get))
            .collect::<Vec<_>>(),
        vec![Some([1.25, -2.5]), Some([3.0, 4.0])]
    );
    assert!(consecutive_legacy_profile_line_endpoints(&payload, &entities[1], &markers).is_empty());
}

#[test]
fn coordinate_lines_use_their_centered_endpoint_pairs() {
    let mut payload = vec![0; 147];
    payload[..SKETCH_MARKER.len()].copy_from_slice(SKETCH_MARKER);
    set_fields(
        &mut payload,
        "@5 ff*8 00 00 80 bf u32:2 @23 05 00 01 00 u16:1 @31 00 00 80 bf 00 00 04 00 @48 \
             f64:1.0 @64 1e 00 f64:2.0 f64:3.0 u32:1 @92 i32:-2",
    );
    payload[142..].copy_from_slice(SKETCH_MARKER);
    let entity = |id: &str, offset, coordinates_m| {
        let mut constructed_marker = lane_marker(
            id,
            "feature",
            0,
            offset,
            SketchInputKind::LineOrCircle,
            Some(coordinates_m),
        );
        constructed_marker.state_value = None;
        constructed_marker
    };
    let line = entity("line", 0, [2.0, 3.0]);
    let first = entity("first", 143, [1.0, 2.0]);
    let second = entity("second", 144, [3.0, 4.0]);
    let markers = [&line, &first, &second];
    assert_eq!(
        coordinate_centered_line_endpoints(&payload, &line, &markers),
        Some([&first, &second])
    );

    let mut extended = vec![0; 139];
    extended[..LEGACY_EXTENDED_SKETCH_MARKER.len()].copy_from_slice(LEGACY_EXTENDED_SKETCH_MARKER);
    extended[5..13].fill(0xff);
    set_fields(
        &mut extended,
        "@13 00 00 80 bf u32:2 @23 04 00 02 00 u16:1 @31 00 00 80 bf 00 00 04 00 @48 f64:1.0 \
             1e 00 f64:2.0 f64:3.0 @76 u16:1 @82 u16:1 i32:-2 @130 u32:7",
    );
    extended[134..].copy_from_slice(SKETCH_MARKER);
    let mut extended_line = line.clone();
    extended_line.coordinates_m = None;
    let markers = [&extended_line, &first, &second];
    assert_eq!(
        coordinate_centered_line_endpoints(&extended, &extended_line, &markers),
        Some([&first, &second])
    );
    extended[84] ^= 1;
    assert_eq!(
        coordinate_centered_line_endpoints(&extended, &extended_line, &markers),
        None
    );
}

#[test]
fn current_coordinate_line_uses_its_single_local_link() {
    let mut payload = vec![0; 157];
    payload[..SKETCH_MARKER.len()].copy_from_slice(SKETCH_MARKER);
    set_fields(
        &mut payload,
        "@5 ff*8 00 00 80 bf u32:1 @23 05 00 01 00 u16:1 @31 00 00 80 bf 00 00 04 00 @48 \
             f64:1.0 @64 1e 00 @82 00 00 01 00 u16:0xbc87 u16:22",
    );
    payload[90..94].fill(0xff);
    payload[102..106].copy_from_slice(&(-2i32).to_le_bytes());
    payload[152..].copy_from_slice(SKETCH_MARKER);
    let entity = |id: &str, offset, local_id, kind, coordinates_m: Option<[f64; 2]>| {
        let mut constructed_marker = lane_marker(id, "feature", 0, offset, kind, coordinates_m)
            .with_test_identity(None, local_id);
        constructed_marker.state_value = None;
        constructed_marker
    };
    let line = entity(
        "line",
        0,
        Some(1),
        SketchInputKind::LineOrCircle,
        Some([2.0, 3.0]),
    );
    let endpoint = entity(
        "endpoint",
        153,
        Some(22),
        SketchInputKind::Point,
        Some([4.0, 5.0]),
    );
    assert_eq!(
        current_coordinate_linked_line_endpoints(&payload, &line, &[&line, &endpoint]),
        Some([&line, &endpoint])
    );
}

#[test]
fn current_coordinate_line_accepts_a_coordinate_bearing_curve_vertex() {
    let mut payload = vec![0; 157];
    payload[..SKETCH_MARKER.len()].copy_from_slice(SKETCH_MARKER);
    set_fields(
        &mut payload,
        "@5 ff*8 00 00 80 bf u32:1 @23 05 00 01 00 u16:1 @31 00 00 80 bf 00 00 04 00 @48 \
             f64:1.0 @64 1e 00 @82 00 00 01 00 u16:0xbc87 u16:22",
    );
    payload[90..94].fill(0xff);
    payload[102..106].copy_from_slice(&(-2i32).to_le_bytes());
    payload[152..].copy_from_slice(SKETCH_MARKER);
    let entity = |id: &str, offset, local_id, kind, coordinates_m: Option<[f64; 2]>| {
        let mut constructed_marker = lane_marker(id, "feature", 0, offset, kind, coordinates_m)
            .with_test_identity(None, local_id);
        constructed_marker.state_value = None;
        constructed_marker
    };
    let line = entity(
        "line",
        0,
        Some(1),
        SketchInputKind::LineOrCircle,
        Some([2.0, 3.0]),
    );
    let endpoint = entity(
        "curve-vertex",
        153,
        Some(22),
        SketchInputKind::LineOrCircle,
        Some([4.0, 5.0]),
    );
    assert_eq!(
        current_coordinate_linked_line_endpoints(&payload, &line, &[&line, &endpoint]),
        Some([&line, &endpoint])
    );
}

#[test]
fn extended_wide_selected_axis_uses_object_ids_then_one_based_point_roster() {
    let mut payload = vec![0; 92 + LEGACY_EXTENDED_SKETCH_MARKER.len()];
    payload[..LEGACY_EXTENDED_SKETCH_MARKER.len()].copy_from_slice(LEGACY_EXTENDED_SKETCH_MARKER);
    payload[5..13].fill(0xff);
    set_fields(
        &mut payload,
        "@13 00 00 80 bf u32:2 @23 04 00 02 00 02 00 00 00 00 00 80 bf 00 00 0c 00 @48 \
             f64:1.0 @66 u16:2 @72 f64:-1.0 00 00 02 00",
    );
    payload[88..92].fill(0xff);
    payload[92..].copy_from_slice(LEGACY_EXTENDED_SKETCH_MARKER);
    let entity =
        |id: &str, offset: u64, object_index: Option<u32>, coordinates_m: Option<[f64; 2]>| {
            lane_marker(
                id,
                "sketch",
                0,
                offset,
                if coordinates_m.is_some() {
                    SketchInputKind::Point
                } else {
                    SketchInputKind::LineOrCircle
                },
                coordinates_m,
            )
            .with_test_identity(object_index, None)
        };
    let curve = entity("curve", 0, Some(8), None);
    let first = entity("first", 10, Some(1), Some([0.0, 0.0]));
    let second = entity("second", 20, Some(3), Some([1.0, 0.0]));
    let third = entity("third", 30, Some(20), Some([2.0, 0.0]));
    let markers = [&curve, &first, &second, &third];

    assert_eq!(
        extended_wide_selected_axis_endpoints(&payload, &curve, &markers)
            .expect("object-index endpoints")
            .map(crate::records::SketchInputEntity::id),
        ["first", "second"]
    );

    payload[64..66].copy_from_slice(&3u16.to_le_bytes());
    assert_eq!(
        extended_wide_selected_axis_endpoints(&payload, &curve, &markers)
            .expect("one-based roster endpoints")
            .map(crate::records::SketchInputEntity::id),
        ["third", "second"]
    );
}

#[test]
fn current_line_resolves_one_based_point_roster_endpoints() {
    let mut payload = vec![0; 84 + SKETCH_MARKER.len()];
    payload[..SKETCH_MARKER.len()].copy_from_slice(SKETCH_MARKER);
    payload[5..13].fill(0xff);
    set_fields(
        &mut payload,
        "@13 00 00 80 bf u32:1 @23 04 00 02 00 01 00 01 00 00 00 80 bf 00 00 04 00 @48 \
             f64:1.0 u16:2 u16:4 u32:1 f64:-1.0",
    );
    payload[84..].copy_from_slice(SKETCH_MARKER);
    let entity = |id: &str, offset, coordinates_m: Option<[f64; 2]>, kind: SketchInputKind| {
        lane_marker(id, "sketch", 0, offset, kind, coordinates_m)
    };
    let curve = entity("curve", 0, None, SketchInputKind::LineOrCircle);
    let points = [
        entity("first", 10, Some([0.0, 0.0]), SketchInputKind::Point),
        entity("second", 20, Some([1.0, 0.0]), SketchInputKind::Point),
        entity("third", 30, Some([1.0, 1.0]), SketchInputKind::Point),
        entity("fourth", 40, Some([0.0, 1.0]), SketchInputKind::Point),
    ];
    let markers = std::iter::once(&curve)
        .chain(points.iter())
        .collect::<Vec<_>>();

    let endpoints = one_based_point_roster_line_endpoint_markers(&payload, &curve, &markers)
        .expect("one-based point roster");
    assert_eq!(
        endpoints.map(crate::records::SketchInputEntity::id),
        ["second", "fourth"]
    );

    let arc = entity("arc", 50, None, SketchInputKind::Arc);
    let mixed = markers
        .iter()
        .copied()
        .chain(std::iter::once(&arc))
        .collect::<Vec<_>>();
    assert_eq!(
        one_based_point_roster_line_endpoint_markers(&payload, &curve, &mixed),
        None
    );

    payload[56..58].fill(0);
    assert_eq!(
        one_based_point_roster_line_endpoint_markers(&payload, &curve, &markers),
        None
    );
}

#[test]
fn legacy_geometry_locus_line_resolves_zero_based_point_roster_endpoints() {
    let mut payload = vec![0; 84 + LEGACY_SKETCH_MARKER.len()];
    payload[..LEGACY_SKETCH_MARKER.len()].copy_from_slice(LEGACY_SKETCH_MARKER);
    payload[5..13].fill(0xff);
    set_fields(
        &mut payload,
        "@13 00 00 80 bf @23 05 00 01 00 01 00 01 00 00 00 80 bf 00 00 05 00 @48 f64:1.0 \
             u16:1 u16:3 u32:1 f64:-1.0 @76 u32:5 u32:4",
    );
    payload[84..].copy_from_slice(LEGACY_SKETCH_MARKER);
    let entity = |id: &str, offset, coordinates_m: Option<[f64; 2]>, kind: SketchInputKind| {
        lane_marker(id, "sketch", 0, offset, kind, coordinates_m)
    };
    let curve = entity("curve", 0, None, SketchInputKind::LineOrCircle);
    let points = [
        entity("first", 10, Some([0.0, 0.0]), SketchInputKind::Point),
        entity("second", 20, Some([1.0, 0.0]), SketchInputKind::Point),
        entity("third", 30, Some([1.0, 1.0]), SketchInputKind::Point),
        entity("fourth", 40, Some([0.0, 1.0]), SketchInputKind::Point),
    ];
    let markers = std::iter::once(&curve)
        .chain(points.iter())
        .collect::<Vec<_>>();

    let endpoints = legacy_point_roster_line_endpoint_markers(&payload, &curve, &markers)
        .expect("zero-based point roster");
    assert_eq!(
        endpoints.map(crate::records::SketchInputEntity::id),
        ["second", "fourth"]
    );

    payload[80..84].fill(0xff);
    assert_eq!(
        legacy_point_roster_line_endpoint_markers(&payload, &curve, &markers),
        None
    );
}

#[test]
fn terminal_legacy_indexed_curve_retains_its_sibling_line_kind() {
    let detail = 84;
    let mut payload = vec![0; detail * 2];
    for offset in [0, detail] {
        payload[offset..offset + LEGACY_EXTENDED_SKETCH_MARKER.len()]
            .copy_from_slice(LEGACY_EXTENDED_SKETCH_MARKER);
        payload[offset + 5..offset + 13].fill(0xff);
        set_fields(
            &mut payload[offset..],
            "@13 00 00 80 bf @23 05 00 01 00 01 00 @31 00 00 80 bf 00 00 04 00 @48 f64:1.0 \
                 @60 u32:1 f64:-1.0",
        );
    }
    let entity = |id: &str, offset, kind| lane_marker(id, "sketch", 0, offset, kind, None);
    let sibling = entity("sibling", 0, SketchInputKind::LineOrCircle);
    let terminal = entity(
        "terminal",
        cadmpeg_core::decode::u64_from_index(detail),
        SketchInputKind::Arc,
    );

    assert!(legacy_terminal_indexed_profile_line(
        &payload,
        &terminal,
        &[&sibling, &terminal],
    ));
    assert!(!legacy_terminal_indexed_profile_line(
        &payload,
        &terminal,
        &[&terminal],
    ));
}

#[test]
fn native_owner_operand_keeps_a_missing_source_index() {
    let relation = SketchInputEntity::new(
        "relation",
        "lane",
        0,
        0,
        SketchInputKind::Relation(crate::records::SketchRelationKind::Horizontal),
    );
    let mut owner = SketchInputEntity::new("owner", "lane", 1, 1, SketchInputKind::LineOrCircle);
    owner.links = crate::records::SketchInputLinks::new(
        0,
        vec![SketchInputLink {
            local_id: 4,
            entity_ref: relation.id().to_string(),
        }],
    );
    for index in [None, Some(7)] {
        owner = owner.with_test_identity(owner.object_index(), index);
        let markers = HashMap::from([(relation.id(), &relation), (owner.id(), &owner)]);
        let Some(SketchConstraintDefinitionInput::Native { operands, .. }) =
            typed_marker_relation_definition(
                &cadmpeg_core::decode::test_support::service_decode_context(),
                &relation,
                &markers,
                &HashMap::new(),
            )
            .unwrap()
        else {
            panic!("native relation");
        };
        assert_eq!(
            operands
                .iter()
                .map(|operand| operand.object_index)
                .collect::<Vec<_>>(),
            vec![index]
        );
    }
}

#[test]
fn ellipse_membership_rejects_nonfinite_intermediates() {
    use crate::design_read::sketches::{SketchEntity, SketchGeometryDefinition};
    use cadmpeg_ir::{
        design::ids::{SketchEntityId, SketchId},
        math::Point2,
        scalar::{Angle, Length},
    };
    let ellipse = |center| {
        SketchEntity::new(
            mint::<SketchEntityId>("sldprt:model:sketch-entity#ellipse-regression"),
            mint::<SketchId>("sldprt:model:sketch#ellipse-regression"),
            SketchGeometryDefinition::Ellipse {
                center,
                major_angle: Angle::new(0.).unwrap(),
                radii: crate::design_read::sketches::EllipseRadii {
                    major_radius: Length::new(1.).unwrap(),
                    minor_radius: Length::new(0.5).unwrap(),
                },
                bounds: None,
            }
            .try_into()
            .unwrap(),
        )
    };
    assert!(!super::sketch_entity_contains_point(
        &ellipse(Point2::new(-1e308, 0.)),
        Point2::new(1e308, 0.)
    ));
    assert!(super::sketch_entity_contains_point(
        &ellipse(Point2::new(0., 0.)),
        Point2::new(1., 0.)
    ));
    assert!(!super::sketch_entity_contains_point(
        &ellipse(Point2::new(0., 0.)),
        Point2::new(2., 0.)
    ));
}

#[test]
fn numerical_followup_membership_preserves_large_finite_geometry() {
    use crate::design_read::sketches::{SketchEntity, SketchGeometryDefinition};
    use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
    use cadmpeg_ir::math::Point2;
    let entity = |geometry: SketchGeometryDefinition| {
        SketchEntity::new(
            mint::<SketchEntityId>("sldprt:test:entity#numeric"),
            mint::<SketchId>("sldprt:test:sketch#numeric"),
            geometry.try_into().unwrap(),
        )
    };
    let line = entity(SketchGeometryDefinition::Line {
        start: Point2::new(0., 0.),
        end: Point2::new(1e200, 0.),
    });
    assert!(super::sketch_entity_contains_point(
        &line,
        Point2::new(5e199, 0.)
    ));
    assert!(!super::sketch_entity_contains_point(
        &line,
        Point2::new(5e199, 1.)
    ));
}

/// The computed angle of the start of an arc can round to a value below the
/// stored start angle, which wraps to almost a full turn.
#[test]
fn both_ends_of_a_bounded_conic_lie_on_it() {
    use crate::design_read::sketches::{EllipseRadii, SketchEntity, SketchGeometryDefinition};
    use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
    use cadmpeg_ir::math::Point2;
    use cadmpeg_ir::scalar::{Angle, Length};
    let entity = |geometry: SketchGeometryDefinition| {
        SketchEntity::new(
            mint::<SketchEntityId>("sldprt:test:entity#ends"),
            mint::<SketchId>("sldprt:test:sketch#ends"),
            geometry.try_into().unwrap(),
        )
    };
    let center = Point2::new(12.5, -3.25);
    let (major, minor) = (7.3_f64, 4.1_f64);
    let angle = |value| Angle::new(value).unwrap();
    let length = |value| Length::new(value).unwrap();
    let end = 1.5_f64;
    for step in 1..1000 {
        let start = 0.001 * f64::from(step);
        let arc = entity(SketchGeometryDefinition::Arc {
            center,
            radius: length(major),
            start_angle: angle(start),
            end_angle: angle(end),
        });
        let ellipse = entity(SketchGeometryDefinition::Ellipse {
            center,
            major_angle: angle(0.0),
            radii: EllipseRadii {
                major_radius: length(major),
                minor_radius: length(minor),
            },
            bounds: Some([angle(start), angle(end)]),
        });
        for (curve, across) in [(&arc, major), (&ellipse, minor)] {
            let at = |t: f64| Point2::new(center.u + major * t.cos(), center.v + across * t.sin());
            let on = |t| super::sketch_entity_contains_point(curve, at(t));
            assert!(on(start) && on(end), "start {start}");
            assert!(!on(start - 1.0e-6) && !on(end + 1.0e-6), "start {start}");
        }
    }
}

mod endpoint_probes;

#[test]
fn binary_curve_relation_does_not_replace_point_handles_by_incident_curves() {
    use crate::records::{SketchInputLinks, SketchRelationKind};
    use cadmpeg_ir::design::ids::SketchEntityId;
    use cadmpeg_ir::design::stated_relation::SketchLocus;
    let context = cadmpeg_core::decode::test_support::service_decode_context();
    let mut relation = SketchInputEntity::new(
        "relation",
        "lane",
        0,
        0,
        SketchInputKind::Relation(SketchRelationKind::Tangent),
    );
    relation.links = SketchInputLinks::new(
        0,
        vec![
            SketchInputLink {
                local_id: 8,
                entity_ref: "first".into(),
            },
            SketchInputLink {
                local_id: 10,
                entity_ref: "second".into(),
            },
        ],
    );
    let first_curve = mint::<SketchEntityId>("synthetic:test:curve#first");
    let second_curve = mint::<SketchEntityId>("synthetic:test:curve#second");
    let loci = HashMap::from([
        (
            "first".into(),
            vec![SketchLocus::Start(first_curve.clone())],
        ),
        (
            "second".into(),
            vec![SketchLocus::End(second_curve.clone())],
        ),
    ]);
    for point_kind in [SketchInputKind::Point, SketchInputKind::ConstrainedPoint] {
        let first = SketchInputEntity::new("first", "lane", 1, 1, point_kind);
        let second = SketchInputEntity::new("second", "lane", 2, 2, point_kind);
        let markers = HashMap::from([
            (relation.id(), &relation),
            (first.id(), &first),
            (second.id(), &second),
        ]);
        let Some(SketchConstraintDefinitionInput::Native { operands, .. }) =
            typed_marker_relation_definition(&context, &relation, &markers, &loci).unwrap()
        else {
            panic!("point operands remain native");
        };
        assert_eq!(
            operands.iter().map(|x| x.object_index).collect::<Vec<_>>(),
            vec![Some(8), Some(10)]
        );
    }
    let first = SketchInputEntity::new("first", "lane", 1, 1, SketchInputKind::LineOrCircle);
    let second = SketchInputEntity::new("second", "lane", 2, 2, SketchInputKind::LineOrCircle);
    let markers = HashMap::from([
        (relation.id(), &relation),
        (first.id(), &first),
        (second.id(), &second),
    ]);
    assert!(
        matches!(typed_marker_relation_definition(&context, &relation, &markers, &loci).unwrap(),
        Some(SketchConstraintDefinitionInput::Tangent { first, second })
            if first == first_curve && second == second_curve)
    );
}
