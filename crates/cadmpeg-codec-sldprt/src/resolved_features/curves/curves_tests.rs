//! Tests for the `curves` module.

use super::super::endpoints::minor_arc_geometry;
use super::{
    closed_marker_profiles_allowing_shared_endpoints, complete_ordered_compact_line_profile,
    ordered_compact_line_profile, ordered_rectangle_corners,
};
use crate::design_read::sketches::{SketchEntity, SketchGeometry, SketchGeometryDefinition};
use crate::records::{SketchInputEntity, SketchInputKind};
use crate::test_support::design::line_entity;
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::{Angle, Length};

const EPS_ARC_CONNECT: f64 = 1.0e-9;
const EPS_ANGLE_E12: f64 = 1.0e-12;
const EPS_ANGLE_E9: f64 = 1.0e-9;

/// A sketch entity holding `definition`, with its native and endpoint records.
fn sketch_entity(
    sketch: &SketchId,
    id: &str,
    definition: SketchGeometryDefinition,
    native_ref: &str,
    endpoint_refs: &[&str],
) -> SketchEntity {
    SketchEntity::new(
        SketchEntityId::mint(id).unwrap(),
        sketch.clone(),
        SketchGeometry::try_from(definition).unwrap(),
    )
    .with_native_ref(Some(native_ref.into()))
    .with_endpoint_refs(endpoint_refs.iter().map(|id| (*id).into()).collect())
}

/// A marker geometry that no native record has solved.
fn unsolved_marker_geometry() -> SketchGeometryDefinition {
    SketchGeometryDefinition::Native {
        native_kind: cadmpeg_core::text::NonBlankString::new("sldprt:marker-geometry:2")
            .expect("nonempty source identity"),
    }
}

fn resolve_connected_arc_test(entities: &mut [SketchEntity], tolerance: f64) {
    super::resolve_connected_marker_arcs(entities, tolerance);
}

#[test]
fn shared_endpoint_block_cycles_remain_profile_chains() {
    let sketch = SketchId::mint("synthetic:test:id#block-sketch").unwrap();
    let line = |id, start: &str, end: &str| {
        let definition = SketchGeometryDefinition::Line {
            start: Point2::new(0.0, 0.0),
            end: Point2::new(1.0, 0.0),
        };
        sketch_entity(&sketch, id, definition, id, &[start, end])
    };
    let entities = vec![
        line("synthetic:test:id#bottom", "p0", "p1"),
        line("synthetic:test:id#right", "p1", "p2"),
        line("synthetic:test:id#top", "p2", "p3"),
        line("synthetic:test:id#left", "p3", "p0"),
        line("synthetic:test:id#diagonal", "p0", "p2"),
    ];

    assert!(super::closed_marker_profiles(&entities).is_empty());
    let profiles = closed_marker_profiles_allowing_shared_endpoints(&entities);
    assert_eq!(profiles.len(), 1);
    assert_eq!(profiles[0].len(), 4);
}

#[test]
fn compact_rectangle_requires_each_axis_corner_exactly_once() {
    let corners = [
        Point2::new(25.75, 14.15),
        Point2::new(-25.75, -14.15),
        Point2::new(-25.75, 14.15),
        Point2::new(25.75, -14.15),
    ];
    assert_eq!(
        ordered_rectangle_corners(&corners),
        Some([
            Point2::new(-25.75, -14.15),
            Point2::new(25.75, -14.15),
            Point2::new(25.75, 14.15),
            Point2::new(-25.75, 14.15),
        ])
    );

    let duplicate = [corners[0], corners[0], corners[2], corners[3]];
    assert_eq!(ordered_rectangle_corners(&duplicate), None);
    let non_rectangular = [
        corners[0],
        corners[1],
        corners[2],
        Point2::new(24.0, -14.15),
    ];
    assert_eq!(ordered_rectangle_corners(&non_rectangular), None);
}

#[test]
fn compact_line_endpoint_pairs_form_one_oriented_cycle() {
    let marker = {
        let marker_id: String = "marker".into();
        let marker_parent: String = "lane".into();
        let mut constructed_marker =
            SketchInputEntity::new(marker_id, marker_parent, 0, 0, SketchInputKind::Point);
        constructed_marker.feature_ref = None;
        constructed_marker.state_value = None;
        constructed_marker.coordinates_m = None;
        constructed_marker.links = None;
        constructed_marker
    };
    let point = |u, v| Point2::new(u, v);
    let lines = vec![
        (
            SketchEntityId::mint("synthetic:test:id#top").unwrap(),
            &marker,
            &marker,
            point(0.0, 1.0),
            point(1.0, 1.0),
        ),
        (
            SketchEntityId::mint("synthetic:test:id#bottom").unwrap(),
            &marker,
            &marker,
            point(0.0, 0.0),
            point(1.0, 0.0),
        ),
        (
            SketchEntityId::mint("synthetic:test:id#right").unwrap(),
            &marker,
            &marker,
            point(1.0, 0.0),
            point(1.0, 1.0),
        ),
        (
            SketchEntityId::mint("synthetic:test:id#left").unwrap(),
            &marker,
            &marker,
            point(0.0, 1.0),
            point(0.0, 0.0),
        ),
    ];

    let profile = ordered_compact_line_profile(&lines).expect("closed line cycle");
    assert_eq!(
        profile
            .iter()
            .map(|use_| (use_.entity.as_str(), use_.reversed))
            .collect::<Vec<_>>(),
        [
            ("synthetic:test:id#top", false),
            ("synthetic:test:id#right", true),
            ("synthetic:test:id#bottom", true),
            ("synthetic:test:id#left", true)
        ]
    );
    assert_eq!(complete_ordered_compact_line_profile(&lines, 5), None);
}

#[test]
fn bounded_arc_normalization_uses_angular_tolerance() {
    let geometry = minor_arc_geometry(
        Point2::new(10.0, 0.0),
        Point2::new(0.0, -10.0),
        Point2::new(0.0, 0.0),
        4.0,
    );
    let Some(SketchGeometryDefinition::Arc {
        start_angle,
        end_angle,
        ..
    }) = geometry.as_ref().map(SketchGeometry::definition)
    else {
        panic!("valid bounded arc should resolve");
    };
    let sweep = (end_angle.get() - start_angle.get()).rem_euclid(std::f64::consts::TAU);
    assert!(sweep <= std::f64::consts::PI + EPS_ANGLE_E9);
    assert!((start_angle.get() + std::f64::consts::FRAC_PI_2).abs() < EPS_ANGLE_E12);
    assert!(end_angle.get().abs() < EPS_ANGLE_E12);
}

#[test]
fn connected_marker_arc_uses_one_resolved_arc_in_a_closed_cycle() {
    let sketch = SketchId::mint("synthetic:test:id#sketch").unwrap();
    let key = |id: &'static str| id.rsplit_once('#').map_or(id, |(_, key)| key);
    let point = |id, position| {
        let definition = SketchGeometryDefinition::Point { position };
        sketch_entity(&sketch, id, definition, key(id), &[])
    };
    let line = |id, start: &str, end: &str, start_position, end_position| {
        let definition = SketchGeometryDefinition::Line {
            start: start_position,
            end: end_position,
        };
        sketch_entity(&sketch, id, definition, key(id), &[start, end])
    };
    let center = Point2::new(9.5, 0.0);
    let radius = (9.5_f64.powi(2) + 2.0_f64.powi(2)).sqrt();
    let mut entities = vec![
        point("synthetic:test:id#left-top", Point2::new(0.0, 2.0)),
        point("synthetic:test:id#left-bottom", Point2::new(0.0, -2.0)),
        point("synthetic:test:id#right-top", Point2::new(19.0, 2.0)),
        point("synthetic:test:id#right-bottom", Point2::new(19.0, -2.0)),
        line(
            "synthetic:test:id#top",
            "left-top",
            "right-top",
            Point2::new(0.0, 2.0),
            Point2::new(19.0, 2.0),
        ),
        line(
            "synthetic:test:id#bottom",
            "right-bottom",
            "left-bottom",
            Point2::new(19.0, -2.0),
            Point2::new(0.0, -2.0),
        ),
        sketch_entity(
            &sketch,
            "synthetic:test:id#left-arc",
            SketchGeometryDefinition::Arc {
                center,
                radius: Length::new(radius).unwrap(),
                start_angle: Angle::new((2.0_f64).atan2(-9.5)).unwrap(),
                end_angle: Angle::new((-2.0_f64).atan2(-9.5)).unwrap(),
            },
            "left-arc",
            &["left-top", "left-bottom"],
        ),
        sketch_entity(
            &sketch,
            "synthetic:test:id#right-arc",
            unsolved_marker_geometry(),
            "right-arc",
            &["right-top", "right-bottom"],
        ),
    ];

    let mut ambiguous_entities = entities.clone();
    let witness = &ambiguous_entities[6];
    let duplicate_witness = SketchEntity::new(
        SketchEntityId::mint("synthetic:test:id#left-arc-duplicate").unwrap(),
        witness.sketch.clone(),
        witness.geometry.clone(),
    )
    .with_construction(witness.construction)
    .with_native_ref(Some("left-arc-duplicate".into()))
    .with_geometry_ref(witness.geometry_ref.clone())
    .with_endpoint_refs(witness.endpoint_refs.clone());
    ambiguous_entities.push(duplicate_witness);
    resolve_connected_arc_test(&mut ambiguous_entities, EPS_ARC_CONNECT);
    assert!(matches!(*ambiguous_entities[7].geometry.definition(),
        SketchGeometryDefinition::Native { ref native_kind }
            if native_kind == "sldprt:marker-geometry:2"
    ));

    resolve_connected_arc_test(&mut entities, EPS_ARC_CONNECT);

    assert!(matches!(*entities[7].geometry.definition(),
        SketchGeometryDefinition::Arc {
            center: actual_center,
            radius: actual_radius,
            ..
        } if actual_center == center && actual_radius.get() == radius
    ));
}

#[test]
fn native_reference_index_matches_the_first_feature_scan() {
    use crate::design_read::nodes::{Node, Role};
    use cadmpeg_ir::design::ids::FeatureId;

    let mut state = 0x2545_f491_u64;
    let mut next = |bound: u64| {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (state >> 33) % bound
    };
    for _ in 0..200 {
        let features = (0..next(12))
            .map(|position| {
                let native = next(6);
                Node {
                    id: FeatureId::mint(format!("synthetic:test:id#feature-{position}"))
                        .expect("identity grammar"),
                    name: None,
                    suppressed: false,
                    native_ref: if native > 0 {
                        format!("native-{native}")
                    } else {
                        String::new()
                    },
                    role: Role::Sketch(None),
                    references: Vec::new(),
                    repeats: None,
                }
            })
            .collect::<Vec<_>>();
        let indexed = super::nodes_by_record(&features);
        for native in (0..7).map(|native| format!("native-{native}")) {
            let scanned = features.iter().find(|feature| feature.native_ref == native);
            assert_eq!(
                indexed.get(native.as_str()).map(|feature| &feature.id),
                scanned.map(|feature| &feature.id)
            );
        }
    }
}

#[test]
fn a_profile_arc_whose_sweep_opposes_its_endpoint_references_reverses() {
    let sketch = SketchId::mint("synthetic:test:id#d-sketch").unwrap();
    let a = Point2::new(-1.0, 0.0);
    let b = Point2::new(1.0, 0.0);
    // The chord runs from A to B; the upper semicircle sweeps counter-clockwise
    // from B to A while its endpoint references list A first.
    let chord = line_entity("synthetic:test:id#chord", &sketch, a, b)
        .with_endpoint_refs(vec!["a".into(), "b".into()]);
    let arc = SketchEntity::new(
        SketchEntityId::mint("synthetic:test:id#arc").unwrap(),
        sketch,
        SketchGeometry::try_from(SketchGeometryDefinition::Arc {
            center: Point2::new(0.0, 0.0),
            radius: Length::new(1.0).unwrap(),
            start_angle: Angle::new(0.0).unwrap(),
            end_angle: Angle::new(std::f64::consts::PI).unwrap(),
        })
        .unwrap(),
    )
    .with_endpoint_refs(vec!["a".into(), "b".into()]);
    let profiles = super::closed_marker_profiles(&[chord, arc]);
    assert_eq!(profiles.len(), 1);
    assert_eq!(
        profiles[0]
            .iter()
            .map(|use_| (use_.entity.as_str(), use_.reversed))
            .collect::<Vec<_>>(),
        [
            ("synthetic:test:id#chord", false),
            ("synthetic:test:id#arc", false)
        ]
    );
}

#[test]
fn minor_arc_angles_crossing_pi_keeps_end_above_start() {
    let eps = 1.0e-12;
    let (start_a, end_a, rev_a) = super::super::endpoints::minor_arc_angles(2.5, -2.5);
    assert!(!rev_a);
    assert!(end_a > start_a);
    assert!((start_a - 2.5).abs() < eps);
    assert!(((end_a - start_a) - (std::f64::consts::TAU - 5.0)).abs() < eps);

    let (start_b, end_b, rev_b) = super::super::endpoints::minor_arc_angles(-2.5, 2.5);
    assert!(rev_b);
    assert!(end_b > start_b);
    assert!((start_b - 2.5).abs() < eps);
    assert!(((end_b - start_b) - (std::f64::consts::TAU - 5.0)).abs() < eps);
}
