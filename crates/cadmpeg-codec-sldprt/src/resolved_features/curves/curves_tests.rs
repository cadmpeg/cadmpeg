//! Tests for the `curves` module.

use super::super::endpoints::{arc_angles, is_minor_sweep, minor_arc_geometry};
use super::{
    closed_marker_profiles_allowing_shared_endpoints, complete_ordered_compact_line_profile,
    ordered_compact_line_profile, ordered_rectangle_corners,
};
use crate::design_read::sketches::{SketchEntity, SketchGeometry, SketchGeometryDefinition};
use crate::records::{SketchInputEntity, SketchInputKind};
use crate::test_support::design::line_entity;
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::{Angle, Length};
use cadmpeg_test_support::ids::mint;

const EPS_ARC_CONNECT: f64 = 1.0e-9;
const EPS_ANGLE_E12: f64 = 1.0e-12;
const EPS_ANGLE_E9: f64 = 1.0e-9;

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
    let sketch = mint::<SketchId>("synthetic:test:id#block-sketch");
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

    assert!(super::closed_marker_profiles(&entities, &std::collections::HashMap::new()).is_empty());
    let profiles = closed_marker_profiles_allowing_shared_endpoints(
        &entities,
        &std::collections::HashMap::new(),
    );
    assert_eq!(profiles.len(), 1);
    assert_eq!(profiles[0].len(), 4);
}

#[test]
fn a_line_with_a_free_end_does_not_open_the_loop_it_hangs_on() {
    let sketch = mint::<SketchId>("synthetic:test:id#hanging-sketch");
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
        line("synthetic:test:id#hanging", "p0", "p4"),
    ];

    for profiles in [
        super::closed_marker_profiles(&entities, &std::collections::HashMap::new()),
        closed_marker_profiles_allowing_shared_endpoints(
            &entities,
            &std::collections::HashMap::new(),
        ),
    ] {
        assert_eq!(profiles.len(), 1);
        assert_eq!(profiles[0].len(), 4);
    }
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
            mint::<SketchEntityId>("synthetic:test:id#top"),
            &marker,
            &marker,
            point(0.0, 1.0),
            point(1.0, 1.0),
        ),
        (
            mint::<SketchEntityId>("synthetic:test:id#bottom"),
            &marker,
            &marker,
            point(0.0, 0.0),
            point(1.0, 0.0),
        ),
        (
            mint::<SketchEntityId>("synthetic:test:id#right"),
            &marker,
            &marker,
            point(1.0, 0.0),
            point(1.0, 1.0),
        ),
        (
            mint::<SketchEntityId>("synthetic:test:id#left"),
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
    let sketch = mint::<SketchId>("synthetic:test:id#sketch");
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
        mint::<SketchEntityId>("synthetic:test:id#left-arc-duplicate"),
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
    let sketch = mint::<SketchId>("synthetic:test:id#d-sketch");
    let a = Point2::new(-1.0, 0.0);
    let b = Point2::new(1.0, 0.0);
    let chord = line_entity("synthetic:test:id#chord", &sketch, a, b)
        .with_endpoint_refs(vec!["a".into(), "b".into()]);
    let arc = SketchEntity::new(
        mint::<SketchEntityId>("synthetic:test:id#arc"),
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
    let profiles = super::closed_marker_profiles(&[chord, arc], &std::collections::HashMap::new());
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
    let (start_a, end_a, rev_a) = arc_angles(2.5, -2.5, is_minor_sweep);
    assert!(!rev_a);
    assert!(end_a > start_a);
    assert!((start_a - 2.5).abs() < eps);
    assert!(((end_a - start_a) - (std::f64::consts::TAU - 5.0)).abs() < eps);

    let (start_b, end_b, rev_b) = arc_angles(-2.5, 2.5, is_minor_sweep);
    assert!(rev_b);
    assert!(end_b > start_b);
    assert!((start_b - 2.5).abs() < eps);
    assert!(((end_b - start_b) - (std::f64::consts::TAU - 5.0)).abs() < eps);
}

fn arc_of(geometry: &SketchGeometry) -> (Point2, f64, f64) {
    let SketchGeometryDefinition::Arc {
        center,
        start_angle,
        end_angle,
        ..
    } = *geometry.definition()
    else {
        panic!("an arc: {geometry:?}");
    };
    (center.get(), start_angle.get(), end_angle.get())
}

#[test]
fn a_tangent_selects_the_circle_and_not_the_major_sweep() {
    let start = Point2::new(1.0, 0.0);
    for (end, tangent, from) in [
        (Point2::new(0.0, 1.0), [0.0, -1.0], 0.0),
        (
            Point2::new(0.0, -1.0),
            [0.0, 1.0],
            -std::f64::consts::FRAC_PI_2,
        ),
    ] {
        let geometry = super::tangent_bounded_curve(start, end, tangent, EPS_ARC_CONNECT).unwrap();
        let (_, first, last) = arc_of(&geometry);
        let sweep = last - first;
        assert!((sweep - std::f64::consts::FRAC_PI_2).abs() < EPS_ANGLE_E9);
        assert!((first - from).abs() < EPS_ANGLE_E9);
    }
}

#[test]
fn a_closed_ellipse_and_a_loop_with_an_elliptic_arc_are_profiles() {
    let sketch = mint::<SketchId>("synthetic:test:id#ellipse-sketch");
    let ellipse = |bounds| SketchGeometryDefinition::Ellipse {
        center: Point2::new(0.0, 0.0),
        major_angle: Angle::new(0.0).unwrap(),
        radii: crate::design_read::sketches::EllipseRadii {
            major_radius: Length::new(2.0).unwrap(),
            minor_radius: Length::new(1.0).unwrap(),
        },
        bounds,
    };
    let whole = "synthetic:test:id#whole";
    let half = "synthetic:test:id#half";
    let chord = "synthetic:test:id#chord";
    let bounds = Some([0.0, std::f64::consts::PI].map(|angle| Angle::new(angle).unwrap()));
    let line = SketchGeometryDefinition::Line {
        start: Point2::new(-2.0, 0.0),
        end: Point2::new(2.0, 0.0),
    };
    let entities = [
        sketch_entity(&sketch, whole, ellipse(None), "whole", &[]),
        sketch_entity(&sketch, half, ellipse(bounds), "half", &["right", "left"]),
        sketch_entity(&sketch, chord, line, "chord", &["left", "right"]),
    ];
    let profiles = super::closed_marker_profiles(&entities, &std::collections::HashMap::new());
    let ids = profiles
        .iter()
        .map(|profile| {
            profile
                .iter()
                .map(|used| used.entity.as_str())
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    assert_eq!(ids, [vec![whole], vec![half, chord]]);
}

#[test]
fn a_closed_spline_is_a_profile() {
    let sketch = mint::<SketchId>("synthetic:test:id#spline-sketch");
    let corner = Point2::new(5.0, 0.0);
    let poles = vec![corner, Point2::new(9.0, 0.0), Point2::new(5.0, 4.0), corner];
    let knots = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
    let curve = PcurveNurbs::from_lanes(3, knots, poles, None, false).unwrap();
    let closed = SketchGeometryDefinition::Nurbs { curve };
    let id = "synthetic:test:id#spline";
    let ends = ["corner", "corner"];
    let entities = [sketch_entity(&sketch, id, closed, "spline", &ends)];
    let profiles = super::closed_marker_profiles(&entities, &std::collections::HashMap::new());
    let [profile] = profiles.as_slice() else {
        panic!("one profile: {profiles:?}");
    };
    assert!(matches!(profile.as_slice(), [used] if used.entity.as_str() == id));
}

fn slot_record(indices: [u16; 6]) -> Vec<u8> {
    let mut payload = b"\xff\xff\x01\x00\x08\x00sgSlot_c\0\0\0\0\x01\0\0\0".to_vec();
    let at = payload.len();
    payload.extend(crate::test_support::sketch_records::marker_payload(
        crate::resolved_features::SKETCH_MARKER,
        144,
    ));
    let mut put = |offset: usize, bytes: &[u8]| {
        payload[at + offset..at + offset + bytes.len()].copy_from_slice(bytes);
    };
    put(17, &1u32.to_le_bytes());
    put(23, &[5, 0, 1, 0, 1, 0]);
    put(31, &[0, 0, 0x80, 0xbf, 0, 0, 4, 0]);
    put(48, &1.0f64.to_le_bytes());
    for (cell, (tag, index)) in [1u16, 2, 1, 1, 3, 3].into_iter().zip(indices).enumerate() {
        put(72 + cell * 12, &tag.to_le_bytes());
        put(74 + cell * 12, &index.to_le_bytes());
        put(76 + cell * 12, &[0xff; 4]);
    }
    payload
}

#[test]
fn the_second_end_of_a_slot_bows_away_from_the_first() {
    let sketch = mint::<SketchId>("synthetic:test:id#slot-sketch");
    let payload = slot_record([0, 1, 2, 3, 4, 5]);
    let start_of_record = payload.len() - 144;
    let points = [
        [0.0, -1.0],
        [4.0, -1.0],
        [4.0, 1.0],
        [0.0, 1.0],
        [0.0, 0.0],
        [4.0, 0.0],
    ];
    for [mirror, reversed] in [[false, false], [false, true], [true, false], [true, true]] {
        let points = points.map(|[u, v]| [u, if mirror { -v } else { v }]);
        let marker = |id: &str, offset: usize, kind| {
            SketchInputEntity::new(
                id.to_owned(),
                "lane".to_owned(),
                0,
                u64::try_from(offset).unwrap(),
                kind,
            )
        };
        let mut markers = Vec::new();
        for (index, name) in ["bottom", "right", "top", "left"].iter().enumerate() {
            let kind = SketchInputKind::LineOrCircle;
            markers.push(marker(name, start_of_record + index, kind));
        }
        for (index, point) in points.iter().enumerate() {
            let mut point_marker = marker(
                &format!("p{index}"),
                start_of_record + 10 + index,
                SketchInputKind::Point,
            );
            point_marker.coordinates_m = cadmpeg_ir::scalar::FiniteVector::new(*point);
            markers.push(point_marker);
        }
        let markers = markers.iter().collect::<Vec<_>>();
        let at = |index: usize| Point2::new(points[index][0], points[index][1]);
        let line = |id, name, start, end, refs: &[&str]| {
            let definition = SketchGeometryDefinition::Line {
                start: at(start),
                end: at(end),
            };
            sketch_entity(&sketch, id, definition, name, refs)
        };
        let right = SketchGeometryDefinition::Arc {
            center: at(5),
            radius: Length::new(1.0).unwrap(),
            start_angle: Angle::new(-std::f64::consts::FRAC_PI_2).unwrap(),
            end_angle: Angle::new(std::f64::consts::FRAC_PI_2).unwrap(),
        };
        let right_refs = if reversed { ["p2", "p1"] } else { ["p1", "p2"] };
        let mut entities = vec![
            line("synthetic:test:id#bottom", "bottom", 0, 1, &["p0", "p1"]),
            sketch_entity(
                &sketch,
                "synthetic:test:id#right",
                right,
                "right",
                &right_refs,
            ),
            line("synthetic:test:id#top", "top", 2, 3, &["p2", "p3"]),
            sketch_entity(
                &sketch,
                "synthetic:test:id#left",
                unsolved_marker_geometry(),
                "left",
                &[],
            ),
        ];
        for index in 0..points.len() {
            let position = SketchGeometryDefinition::Point {
                position: at(index),
            };
            entities.push(sketch_entity(
                &sketch,
                &format!("synthetic:test:id#p{index}"),
                position,
                &format!("p{index}"),
                &[],
            ));
        }
        super::resolve_slot_marker_arcs(&payload, &markers, &mut entities, EPS_ARC_CONNECT);
        let (center, first, last) = arc_of(&entities[3].geometry);
        assert_eq!(center, at(4));
        let middle = f64::midpoint(first, last);
        assert!((middle.cos() + 1.0).abs() < EPS_ANGLE_E9, "{first} {last}");
    }
}

#[test]
fn sketch_plane_frames_rejects_duplicate_source_ids() {
    use crate::design_read::nodes::{Node, Plane, Role};
    use crate::records::{Feature, FeatureHistory, FeatureSource};
    use cadmpeg_ir::design::ids::FeatureId;
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::scalar::OrthogonalPlaneFrame;

    let history = FeatureHistory {
        features: ["first", "second"]
            .into_iter()
            .enumerate()
            .map(|(ordinal, id)| Feature {
                id: id.into(),
                parent: "history".into(),
                ordinal: u32::try_from(ordinal).unwrap(),
                name: id.into(),
                kind: "RefPlane".into(),
                xml_tag: "RefPlane".into(),
                source_id: Some(FeatureSource::try_from("9").unwrap()),
                ..crate::test_support::history::bare_feature(id)
            })
            .collect(),
        ..crate::test_support::history::history(Vec::new())
    };
    let nodes = [("first", 0.0), ("second", 10.0)]
        .into_iter()
        .map(|(id, z)| Node {
            id: mint::<FeatureId>(&format!("synthetic:test:id#{id}")),
            name: Some(id.into()),
            suppressed: false,
            native_ref: id.into(),
            role: Role::Plane(Plane::Placed {
                frame: OrthogonalPlaneFrame::new(
                    Point3::new(0.0, 0.0, z),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                )
                .unwrap(),
                constructed: false,
            }),
            references: Vec::new(),
            repeats: None,
        })
        .collect::<Vec<_>>();
    let frames = super::sketch_plane_frames(&nodes, &[history]);
    assert!(
        !frames.contains_key(&9),
        "duplicate source id 9 must not select the first plane"
    );
}

#[test]
fn three_endpoint_connected_marker_arcs_count_as_assumed() {
    let sketch = mint::<SketchId>("synthetic:test:id#three-pt-sketch");
    let point = |id: &str, position| {
        sketch_entity(
            &sketch,
            &format!("synthetic:test:id#{id}"),
            SketchGeometryDefinition::Point { position },
            id,
            &[],
        )
    };
    let arc = |id: &str, start: &str, end: &str| {
        sketch_entity(
            &sketch,
            &format!("synthetic:test:id#{id}"),
            unsolved_marker_geometry(),
            id,
            &[start, end],
        )
    };
    let mut entities = vec![
        point("p0", Point2::new(0.0, 0.0)),
        point("p1", Point2::new(2.0, 2.0)),
        point("p2", Point2::new(6.0, 0.0)),
        arc("a0", "p0", "p1"),
        arc("a1", "p1", "p2"),
    ];
    let assumed = super::resolve_connected_marker_arcs(&mut entities, EPS_ARC_CONNECT);
    assert_eq!(assumed, 1);
}

#[test]
fn four_endpoint_refs_at_three_positions_count_as_assumed() {
    let sketch = mint::<SketchId>("synthetic:test:id#four-ref-three-pt-sketch");
    let point = |id: &str, position| {
        sketch_entity(
            &sketch,
            &format!("synthetic:test:id#{id}"),
            SketchGeometryDefinition::Point { position },
            id,
            &[],
        )
    };
    let arc = |id: &str, start: &str, end: &str| {
        sketch_entity(
            &sketch,
            &format!("synthetic:test:id#{id}"),
            unsolved_marker_geometry(),
            id,
            &[start, end],
        )
    };
    let mut entities = vec![
        point("p0", Point2::new(0.0, 0.0)),
        point("p1a", Point2::new(2.0, 2.0)),
        point("p1b", Point2::new(2.0, 2.0)),
        point("p2", Point2::new(6.0, 0.0)),
        arc("a0", "p0", "p1a"),
        arc("a1", "p0", "p1b"),
        arc("a2", "p1b", "p2"),
    ];
    let assumed = super::resolve_connected_marker_arcs(&mut entities, EPS_ARC_CONNECT);
    assert_eq!(assumed, 1);
}

#[test]
fn sketch_plane_frames_rejects_source_shared_with_unframed_feature() {
    use crate::design_read::nodes::{Node, Plane, Role};
    use crate::records::{Feature, FeatureHistory, FeatureSource};
    use cadmpeg_ir::design::ids::FeatureId;
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::scalar::OrthogonalPlaneFrame;

    let history = FeatureHistory {
        features: ["framed", "unframed"]
            .into_iter()
            .enumerate()
            .map(|(ordinal, id)| Feature {
                id: id.into(),
                parent: "history".into(),
                ordinal: u32::try_from(ordinal).unwrap(),
                name: id.into(),
                kind: "RefPlane".into(),
                xml_tag: "RefPlane".into(),
                source_id: Some(FeatureSource::try_from("9").unwrap()),
                ..crate::test_support::history::bare_feature(id)
            })
            .collect(),
        ..crate::test_support::history::history(Vec::new())
    };
    let nodes = vec![Node {
        id: mint::<FeatureId>("synthetic:test:id#framed"),
        name: Some("framed".into()),
        suppressed: false,
        native_ref: "framed".into(),
        role: Role::Plane(Plane::Placed {
            frame: OrthogonalPlaneFrame::new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
            constructed: false,
        }),
        references: Vec::new(),
        repeats: None,
    }];
    let frames = super::sketch_plane_frames(&nodes, &[history]);
    assert!(
        !frames.contains_key(&9),
        "source id 9 shared with an unframed feature must not select the framed plane"
    );
}

#[test]
fn lane_sketch_plane_frames_does_not_restore_ambiguous_source_id() {
    use crate::design_read::nodes::{Node, Plane, Role};
    use crate::records::{
        Feature, FeatureHistory, FeatureInputLane, FeatureInputName, FeatureSource, ObjectId,
    };
    use cadmpeg_ir::design::ids::FeatureId;
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::scalar::OrthogonalPlaneFrame;

    let history = FeatureHistory {
        features: ["first", "second"]
            .into_iter()
            .enumerate()
            .map(|(ordinal, id)| Feature {
                id: id.into(),
                parent: "history".into(),
                ordinal: u32::try_from(ordinal).unwrap(),
                name: id.into(),
                kind: "RefPlane".into(),
                xml_tag: "RefPlane".into(),
                source_id: Some(FeatureSource::try_from("9").unwrap()),
                ..crate::test_support::history::bare_feature(id)
            })
            .collect(),
        ..crate::test_support::history::history(Vec::new())
    };
    let nodes = [("first", 0.0), ("second", 10.0)]
        .into_iter()
        .map(|(id, z)| Node {
            id: mint::<FeatureId>(&format!("synthetic:test:id#{id}")),
            name: Some(id.into()),
            suppressed: false,
            native_ref: id.into(),
            role: Role::Plane(Plane::Placed {
                frame: OrthogonalPlaneFrame::new(
                    Point3::new(0.0, 0.0, z),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                )
                .unwrap(),
                constructed: false,
            }),
            references: Vec::new(),
            repeats: None,
        })
        .collect::<Vec<_>>();
    let lane = FeatureInputLane {
        id: "lane".into(),
        configuration: None,
        native_payload: Vec::new().into(),
        classes: Vec::new(),
        names: vec![FeatureInputName {
            id: "name-0".into(),
            parent: "lane".into(),
            ordinal: 0,
            offset: 0,
            object_id: ObjectId::from_value(9),
            value: "first".into(),
        }],
        scalars: Vec::new(),
        relation_bindings: Vec::new(),
        relation_instances: Vec::new(),
        body_selections: Vec::new(),
        edge_selections: Vec::new(),
        surface_selections: Vec::new(),
        generated_surface_identities: Vec::new(),
        references: Vec::new(),
        sketch_entities: Vec::new(),
    };
    let frames = super::lane_sketch_plane_frames(&nodes, &[history], &lane);
    assert!(
        !frames.contains_key(&9),
        "lane_sketch_plane_frames must not restore source id 9 dropped as ambiguous"
    );
}
