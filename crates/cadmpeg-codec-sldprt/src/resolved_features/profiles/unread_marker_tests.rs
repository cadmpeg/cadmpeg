// SPDX-License-Identifier: Apache-2.0

use crate::test_support::history::bare_lane;
use crate::test_support::sketch_records::unstated_marker;
use cadmpeg_test_support::bytes::set_fields;
use cadmpeg_test_support::ids::mint;
use std::collections::BTreeMap;

use crate::design_read::nodes::{Node, Role};
use crate::design_read::sketches::{
    Sketch, SketchEntity, SketchGeometry, SketchGeometryDefinition,
};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::math::Point2;

use super::{
    finalize_unread_marker_entities, project_marker_backed_sketches, ChordConflict,
    HeldListedEntity, HeldMarkerGeometry, ListedEntity, MarkerSketchEntities,
};
use crate::loss::SldprtLossCode;
use crate::records::{
    Feature as NativeFeature, FeatureHistory, FeatureInputLane, FeatureSource, SketchInputEntity,
    SketchInputKind,
};
use crate::resolved_features::sketch_lists::{
    ARC_POINTS_DO_NOT_DEFINE_CIRCLE, CURVE_RECORD_NOT_LISTED,
};
use crate::test_support::sketch_records::marker_payload;

fn input_marker(
    id: &str,
    ordinal: u32,
    kind: SketchInputKind,
    coordinates_m: Option<[f64; 2]>,
) -> SketchInputEntity {
    marker_at(id, ordinal, 0, kind, coordinates_m)
}

fn marker_at(
    id: &str,
    ordinal: u32,
    offset: u64,
    kind: SketchInputKind,
    coordinates_m: Option<[f64; 2]>,
) -> SketchInputEntity {
    unstated_marker(id, "feature-native", ordinal, offset, kind, coordinates_m)
}

fn native_kind(entity: &SketchEntity) -> Option<&str> {
    match entity.geometry.definition() {
        SketchGeometryDefinition::Native { native_kind } => Some(native_kind.as_str()),
        _ => None,
    }
}

fn entity(id: &str, geometry: SketchGeometry) -> SketchEntity {
    SketchEntity::new(
        SketchEntityId::mint(format!("synthetic:test:id#entity-{id}")).unwrap(),
        mint::<SketchId>("synthetic:test:id#sketch"),
        geometry,
    )
    .with_native_ref(Some(format!("marker-{id}")))
}

fn placeholder(kind: &str) -> SketchGeometry {
    SketchGeometry::native(cadmpeg_core::text::NonBlankString::new(kind).unwrap())
}

fn projected_entities(
    markers: Vec<SketchInputEntity>,
    payload: Vec<u8>,
) -> (Vec<SketchEntity>, HeldMarkerGeometry) {
    let (_, entities, held) = projection(markers, payload);
    (entities, held)
}

fn projection(
    markers: Vec<SketchInputEntity>,
    payload: Vec<u8>,
) -> (Vec<Sketch>, Vec<SketchEntity>, HeldMarkerGeometry) {
    charged_projection(markers, payload, &mut Vec::new())
}

fn charged_projection(
    markers: Vec<SketchInputEntity>,
    payload: Vec<u8>,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> (Vec<Sketch>, Vec<SketchEntity>, HeldMarkerGeometry) {
    lanes_projection(&[test_lane("lane", markers, payload)], losses)
}

fn test_lane(id: &str, markers: Vec<SketchInputEntity>, payload: Vec<u8>) -> FeatureInputLane {
    FeatureInputLane {
        native_payload: payload.into(),
        sketch_entities: markers,
        ..bare_lane(id)
    }
}

fn lanes_projection(
    lanes: &[FeatureInputLane],
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> (Vec<Sketch>, Vec<SketchEntity>, HeldMarkerGeometry) {
    let histories = vec![FeatureHistory {
        id: "history".into(),
        part_name: None,
        properties: BTreeMap::new(),
        content: Vec::new(),
        configurations: Vec::new(),
        features: vec![NativeFeature {
            id: "feature-native".into(),
            parent: "history".into(),
            xml_tag: "Sketch".into(),
            tree_parent: None,
            source_id: FeatureSource::from_value(1),
            ordinal: 1,
            name: "generated-profile".into(),
            kind: String::new(),
            input_class: None,
            suppressed: false,
            parameters: BTreeMap::new(),
            dimension_properties: BTreeMap::new(),
            properties: BTreeMap::new(),
            text: None,
            content: Vec::new(),
        }],
    }];
    let mut nodes = vec![Node {
        id: mint::<FeatureId>("synthetic:test:id#feature"),
        name: Some("generated-profile".into()),
        suppressed: false,
        native_ref: "feature-native".into(),
        role: Role::Sketch(None),
        references: Vec::new(),
        repeats: None,
    }];
    let mut sketches = Vec::new();
    let mut entities = Vec::new();
    let mut held = HeldMarkerGeometry::default();
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &arena,
        &cadmpeg_core::decode::DecodePolicy::service(),
    )
    .expect("marker profile fixture fits service policy");
    project_marker_backed_sketches(
        &ctx,
        &mut nodes,
        &mut sketches,
        MarkerSketchEntities {
            projected: &mut entities,
            held: &mut held,
            texts: &mut Vec::new(),
        },
        crate::resolved_features::profiles::MarkerSources {
            histories: &histories,
            lanes,
            solid: &crate::resolved_features::stream_readings::SolidEdges::default(),
        },
        losses,
    )
    .expect("marker profile projection fits service policy");
    (sketches, entities, held)
}

#[test]
fn each_placeholder_takes_its_marker_role_and_resolved_geometry_is_untouched() {
    let line = SketchGeometry::try_from(SketchGeometryDefinition::Line {
        start: Point2::new(0.0, 0.0),
        end: Point2::new(1.0, 0.0),
    })
    .unwrap();
    let source_native = placeholder("synthetic:curve");
    let mut entities = vec![
        entity("line", line.clone()),
        entity("source-native", source_native.clone()),
        entity(
            "unread-line-or-circle",
            placeholder("sldprt:marker-geometry:1"),
        ),
        entity("unread-arc", placeholder("sldprt:marker-geometry:2")),
        entity(
            "degenerate",
            placeholder("sldprt:marker-geometry:degenerate-line"),
        ),
    ];
    let mut losses = Vec::new();
    finalize_unread_marker_entities(&mut entities, HeldMarkerGeometry::default(), &mut losses);

    assert_eq!(entities[0].geometry, line);
    assert_eq!(entities[1].geometry, source_native);
    assert_eq!(
        native_kind(&entities[2]),
        Some("sldprt:line-or-circle-handle")
    );
    assert_eq!(native_kind(&entities[3]), Some("sldprt:arc-handle"));
    assert_eq!(
        native_kind(&entities[4]),
        Some("sldprt:line-or-circle-handle")
    );
    assert_eq!(
        losses
            .iter()
            .map(|loss| loss.code.clone())
            .collect::<Vec<_>>(),
        vec![
            SldprtLossCode::SketchHandleUnresolved.kind(),
            SldprtLossCode::SketchHandleUnresolved.kind(),
            SldprtLossCode::SketchLineDegenerate.kind(),
        ]
    );
    assert!(losses[2].message.contains("marker-degenerate coincide"));
}

pub(super) fn inline_arc_record(center: [f64; 2], start: [f64; 2], end: [f64; 2]) -> Vec<u8> {
    let prefix = super::super::LEGACY_EXTENDED_SKETCH_MARKER;
    let mut payload = marker_payload(prefix, 138 + prefix.len());
    set_fields(
        &mut payload,
        "@17 u32:2 @23 05 00 01 00 01 00 @31 00 00 80 bf 00 00 04 00 @48 f64:1.0 12 00",
    );
    for (offset, [u, v]) in [(58, center), (88, start), (104, end)] {
        payload[offset..offset + 8].copy_from_slice(&u.to_le_bytes());
        payload[offset + 8..offset + 16].copy_from_slice(&v.to_le_bytes());
    }
    set_fields(
        &mut payload,
        "@74 u16:11 @84 u32:1 @124 u32:7 00 00 02 00 00 00 u32:5",
    );
    payload[138..].copy_from_slice(prefix);
    payload
}

#[test]
fn an_inline_arc_whose_read_points_define_no_minor_arc_keeps_its_handle() {
    let markers = || {
        vec![
            input_marker("arc", 0, SketchInputKind::Arc, Some([0.0, 0.0])),
            input_marker("point", 1, SketchInputKind::Point, Some([0.002, 0.003])),
        ]
    };

    let (resolved, _) = projected_entities(
        markers(),
        inline_arc_record([0.0, 0.0], [0.001, 0.0], [0.0, 0.001]),
    );
    assert!(
        resolved.iter().any(|entity| {
            entity.native_ref.as_deref() == Some("arc")
                && matches!(
                    entity.geometry.definition(),
                    SketchGeometryDefinition::Arc { .. }
                )
        }),
        "the record reaches the inline-arc reader"
    );

    let (entities, held) = projected_entities(
        markers(),
        inline_arc_record([0.0, 0.0], [0.001, 0.0], [0.001, 1.0e-15]),
    );
    assert!(
        entities
            .iter()
            .all(|entity| entity.native_ref.as_deref() != Some("arc")),
        "the sketch-geometry passes never see the arc handle"
    );
    let [held_arc] = held.handles.as_slice() else {
        panic!("the arc handle keeps its entity");
    };
    assert_eq!(held_arc.native_ref.as_deref(), Some("arc"));
    let id = held_arc.id().clone();

    assert_eq!(
        held.unresolved_reasons.get("arc").copied(),
        Some(CURVE_RECORD_NOT_LISTED)
    );

    let (mut entities, mut held) = projected_entities(
        markers(),
        inline_arc_record([0.0, 0.0], [0.001, 0.0], [0.001, 1.0e-15]),
    );
    held.unresolved_reasons
        .insert("arc".to_owned(), ARC_POINTS_DO_NOT_DEFINE_CIRCLE);
    let mut losses = Vec::new();
    finalize_unread_marker_entities(&mut entities, held, &mut losses);
    let arc = entities
        .iter()
        .position(|entity| entity.native_ref.as_deref() == Some("arc"))
        .expect("finalize adds the held arc handle to its sketch");

    assert_eq!(entities[arc].id(), &id);
    assert_eq!(native_kind(&entities[arc]), Some("sldprt:arc-handle"));
    assert_eq!(entities[arc].helper, None);
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        SldprtLossCode::SketchHandleUnresolved.kind()
    );
    assert!(losses[0].message.contains(id.as_str()));
}

#[test]
fn a_placeholder_with_held_record_geometry_charges_the_losses_held_with_it() {
    let arc = SketchGeometry::try_from(SketchGeometryDefinition::Arc {
        center: Point2::new(0.0, 0.0),
        radius: cadmpeg_ir::scalar::Length::new(1.0).unwrap(),
        start_angle: cadmpeg_ir::scalar::Angle::new(0.0).unwrap(),
        end_angle: cadmpeg_ir::scalar::Angle::new(1.0).unwrap(),
    })
    .unwrap();
    let mut entities = vec![entity("off-chord", placeholder("sldprt:marker-geometry:1"))];
    let mut held = HeldMarkerGeometry::default();
    held.listed.insert(
        (entities[0].sketch.clone(), "marker-off-chord".to_owned()),
        HeldListedEntity::new(
            ListedEntity {
                geometry: arc.clone(),
                endpoints: None,
                center: Some(64),
                construction: Some(false),
                outside_profile: false,
            },
            |offset| (offset == 64).then(|| "stored-center".to_owned()),
            vec![SldprtLossCode::SketchArcRecordOffChord.note("off chord")],
        ),
    );
    let mut losses = Vec::new();
    finalize_unread_marker_entities(&mut entities, held, &mut losses);
    assert_eq!(entities[0].geometry, arc);
    assert_eq!(entities[0].center_ref.as_deref(), Some("stored-center"));
    assert_eq!(
        losses
            .iter()
            .map(|loss| loss.code.clone())
            .collect::<Vec<_>>(),
        vec![SldprtLossCode::SketchArcRecordOffChord.kind()]
    );
}

#[test]
fn a_held_record_line_without_length_is_charged_as_degenerate() {
    let mut entities = vec![entity("no-length", placeholder("sldprt:marker-geometry:1"))];
    let mut held = HeldMarkerGeometry::default();
    held.listed.insert(
        (entities[0].sketch.clone(), "marker-no-length".to_owned()),
        HeldListedEntity::new(
            ListedEntity {
                geometry: placeholder("sldprt:marker-geometry:degenerate-line"),
                endpoints: None,
                center: None,
                construction: Some(true),
                outside_profile: false,
            },
            |_| None,
            Vec::new(),
        ),
    );
    let mut losses = Vec::new();
    finalize_unread_marker_entities(&mut entities, held, &mut losses);
    assert!(entities[0].construction);
    assert_eq!(
        native_kind(&entities[0]),
        Some("sldprt:line-or-circle-handle")
    );
    assert_eq!(losses.len(), 1);
    assert_eq!(losses[0].code, SldprtLossCode::SketchLineDegenerate.kind());
}

#[test]
fn a_later_line_on_a_marker_whose_record_is_not_a_line_charges_the_conflict() {
    let line = SketchGeometry::try_from(SketchGeometryDefinition::Line {
        start: Point2::new(0.0, 0.0),
        end: Point2::new(1.0, 0.0),
    })
    .unwrap();
    let earlier = vec![entity("earlier", line.clone())];
    let mut entities = earlier.clone();
    entities.extend([entity("relation", line.clone()), entity("plain", line)]);
    let mut held = HeldMarkerGeometry::after_finalized(&earlier);
    for marker in ["marker-earlier", "marker-relation"] {
        held.unchecked
            .insert(marker.to_owned(), ChordConflict::Unchecked);
    }
    let mut losses = Vec::new();
    finalize_unread_marker_entities(&mut entities, held, &mut losses);
    let [loss] = losses.as_slice() else {
        panic!("one loss: {losses:?}");
    };
    assert_eq!(loss.code, SldprtLossCode::SketchArcRecordConflict.kind());
    assert_eq!(loss.entity.as_deref(), Some(entities[1].id().as_str()));
    assert!(loss.message.contains("does not compare the record"));
}

/// A profile line in the 84-byte extended layout from roster entry `start` to `end`.
fn rectangle_side_record(start: u16, end: u16) -> Vec<u8> {
    let mut payload = marker_payload(super::super::LEGACY_EXTENDED_SKETCH_MARKER, 84);
    set_fields(
        &mut payload,
        "@17 u32:1 @23 04 00 02 00 u16:1 u16:1 00 00 80 bf 00 00 04 00 @48 f64:1.0 @60 u32:1 f64:-1.0",
    );
    payload[56..58].copy_from_slice(&start.to_le_bytes());
    payload[58..60].copy_from_slice(&end.to_le_bytes());
    payload
}

#[test]
fn a_rectangle_corner_outside_the_coordinate_range_leaves_out_only_the_sides_that_reach_it() {
    const POINTS: u64 = 200;
    const SIDES: usize = 300;
    let drawn = |far: f64| {
        let mut payload = inline_arc_record([0.0, 0.0], [0.001, 0.0], [0.0, 0.001]);
        payload.resize(SIDES, 0);
        let mut markers = vec![input_marker(
            "arc",
            0,
            SketchInputKind::Arc,
            Some([0.0, 0.0]),
        )];
        for (corner, at) in (0_u32..).zip([[0.0, 0.0], [far, 0.0], [far, 0.02], [0.0, 0.02]]) {
            markers.push(marker_at(
                &format!("corner-{corner}"),
                1 + corner,
                POINTS + u64::from(corner),
                SketchInputKind::Point,
                Some(at),
            ));
        }
        for (side, [start, end]) in (0_u32..).zip([[1, 2], [2, 3], [3, 4], [4, 1]]) {
            markers.push(marker_at(
                &format!("side-{side}"),
                5 + side,
                u64::try_from(payload.len()).unwrap(),
                SketchInputKind::LineOrCircle,
                None,
            ));
            payload.extend(rectangle_side_record(start, end));
        }
        let mut losses = Vec::new();
        let (sketches, entities, _) = charged_projection(markers, payload, &mut losses);
        assert_eq!(sketches.len(), 1, "the sketch stays");
        assert!(
            entities.iter().any(|entity| {
                entity.native_ref.as_deref() == Some("arc")
                    && matches!(
                        entity.geometry.definition(),
                        SketchGeometryDefinition::Arc { .. }
                    )
            }),
            "the arc beside the rectangle stays"
        );
        let lines = entities
            .iter()
            .filter(|entity| {
                matches!(
                    entity.geometry.definition(),
                    SketchGeometryDefinition::Line { .. }
                )
            })
            .count();
        let unread = losses
            .iter()
            .any(|loss| loss.code == SldprtLossCode::SketchMarkerRecordUnread.kind());
        (lines, unread)
    };

    assert_eq!(drawn(0.01), (4, false));
    assert_eq!(drawn(1.0e8), (1, true));
}

#[test]
fn a_u_axis_that_leans_out_of_the_plane_is_levelled() {
    use cadmpeg_ir::math::{Point3, Vector3};
    const LEAN: f64 = 1.0e-6;
    let origin = Point3::new(1.0, 2.0, 3.0);
    let normal = Vector3::new(0.0, LEAN.sin(), LEAN.cos());
    let u_axis = Vector3::new(0.0, 1.0, 0.0);
    assert!(super::SketchPlacement::try_resolved(origin, normal, u_axis).is_err());

    let sketch = super::empty_sketch(
        mint::<SketchId>("synthetic:test:id#sketch"),
        &crate::test_support::history::bare_feature("feature"),
        &bare_lane("lane"),
        Some((origin, normal, u_axis)),
        false,
    );
    let (placed, stored_normal, level) = sketch
        .resolved_placement()
        .expect("the frame gives a plane");
    assert_eq!((placed.get(), stored_normal.get()), (origin, normal));
    assert!(level.get().dot(normal).abs() < 1.0e-15);
    assert!((level.get().dot(u_axis) - 1.0).abs() < 1.0e-11);
}

#[test]
fn an_empty_sketch_resolves_for_the_near_parallel_pair() {
    use cadmpeg_ir::math::{Point3, Vector3};
    let s = 1.0 / 3.0_f64.sqrt();
    let origin = Point3::new(0.0, 0.0, 0.0);
    let normal = Vector3::new(s, s, s);
    let u_axis = Vector3::new(s + 1.0e-12, s, s);
    let level = u_axis - normal.scale(normal.dot(u_axis));
    let one_pass = level.unit().map(|level| level.dot(normal).abs());
    let sketch = super::empty_sketch(
        mint::<SketchId>("synthetic:test:id#sketch"),
        &crate::test_support::history::bare_feature("feature"),
        &bare_lane("lane"),
        Some((origin, normal, u_axis)),
        false,
    );
    let Some((_, _, stored)) = sketch.resolved_placement() else {
        panic!("unresolved, one-pass |dot| = {one_pass:?}");
    };
    let dot = stored.get().dot(normal).abs();
    assert!(dot <= 1.0e-15, "|dot| = {dot}");
}

/// The full circle of a compact indexed record of `prefix` through point `rim` about point `center`.
fn drawn_circle(
    prefix: &[u8],
    (code, locus): (u32, [u8; 4]),
    kind: SketchInputKind,
    (rim, center): (u16, u16),
    points: &[Option<[f64; 2]>],
) -> Option<([f64; 2], f64)> {
    let mut payload = marker_payload(prefix, 256);
    payload[17..21].copy_from_slice(&code.to_le_bytes());
    payload[23..27].copy_from_slice(&locus);
    set_fields(
        &mut payload,
        "@27 u16:1 u16:1 00 00 80 bf 00 00 04 00 @48 f64:1.0 @60 u32:1 f64:-1.0 u32:1 @78 i32:-2 i32:-2 i32:-2 i32:-2",
    );
    for (at, index) in [(56, rim), (58, rim), (76, center)] {
        payload[at..at + 2].copy_from_slice(&index.to_le_bytes());
    }
    crate::test_support::sketch_records::put_marker_head(&mut payload, 104, prefix);
    let mut markers = vec![input_marker("circle", 0, kind, None)];
    for (ordinal, at) in (1_u32..).zip(points) {
        markers.push(marker_at(
            &format!("point-{ordinal}"),
            ordinal,
            200 + u64::from(ordinal),
            SketchInputKind::Point,
            *at,
        ));
    }
    let (entities, _) = projected_entities(markers, payload);
    circle_of(&entities, "circle")
}

fn circle_of(entities: &[SketchEntity], id: &str) -> Option<([f64; 2], f64)> {
    entities.iter().find_map(|entity| {
        let SketchGeometryDefinition::Circle { center, radius } = *entity.geometry.definition()
        else {
            return None;
        };
        (entity.native_ref.as_deref() == Some(id))
            .then(|| ([center.get().u, center.get().v], radius.get()))
    })
}

/// The second of the four point records of the sketch has no finite place.
#[test]
fn a_listed_circle_counts_the_point_record_without_coordinates() {
    use crate::test_support::sketch_records::{coded_point_record, sketch_record_head};
    use cadmpeg_test_support::bytes::push_fields;
    for (center, wanted) in [(2u16, Some(([20.0, 0.0], 5.0))), (1, None)] {
        let mut payload = vec![0; 7];
        push_fields(&mut payload, "u32:4 00*6 u32:1");
        let mut markers = Vec::new();
        for (ordinal, [u, v]) in
            (0..).zip([[0.0, 0.0], [f64::NAN, 0.0], [0.02, 0.0], [0.02, 0.005]])
        {
            let at = coded_point_record(&mut payload, 1, u, v);
            markers.push(marker_at(
                &format!("point-{ordinal}"),
                ordinal,
                u64::try_from(at).unwrap(),
                SketchInputKind::Point,
                u.is_finite().then_some([u, v]),
            ));
        }
        payload.extend_from_slice(&[0; 4]);
        let at = u64::try_from(payload.len()).unwrap();
        sketch_record_head(&mut payload);
        push_fields(&mut payload, "u16:3 u16:3 u32:1 f64:-1.0 u32:1");
        payload.extend_from_slice(&center.to_le_bytes());
        push_fields(&mut payload, "i32:-2 i32:-2 i32:-2 i32:-2 00*10");
        markers.push(marker_at(
            "circle",
            4,
            at,
            SketchInputKind::LineOrCircle,
            None,
        ));

        let mut losses = Vec::new();
        let (_, mut entities, held) = charged_projection(markers, payload, &mut losses);
        assert_eq!(circle_of(&entities, "circle"), wanted, "center {center}");
        finalize_unread_marker_entities(&mut entities, held, &mut losses);
        let unread = SldprtLossCode::SketchHandleUnresolved.kind();
        assert_eq!(
            losses.iter().any(|loss| loss.code == unread),
            wanted.is_none()
        );
    }
}

#[test]
fn a_full_circle_takes_its_center_from_the_stored_index() {
    use crate::resolved_features::{LEGACY_EXTENDED_SKETCH_MARKER, SKETCH_MARKER};
    const PROFILE: [u8; 4] = [4, 0, 2, 0];
    const GEOMETRY: [u8; 4] = [5, 0, 1, 0];
    let points = [[0.0, 0.0], [0.01, 0.0], [0.02, 0.0], [0.02, 0.005]].map(Some);
    let mut one_unread = points;
    one_unread[1] = None;
    for (prefix, record, kind) in [
        (
            LEGACY_EXTENDED_SKETCH_MARKER,
            (0, GEOMETRY),
            SketchInputKind::Arc,
        ),
        (
            LEGACY_EXTENDED_SKETCH_MARKER,
            (0, GEOMETRY),
            SketchInputKind::LineOrCircle,
        ),
        (
            LEGACY_EXTENDED_SKETCH_MARKER,
            (1, PROFILE),
            SketchInputKind::LineOrCircle,
        ),
        (SKETCH_MARKER, (2, PROFILE), SketchInputKind::Arc),
    ] {
        assert_eq!(
            drawn_circle(prefix, record, kind, (3, 2), &points),
            Some(([20.0, 0.0], 5.0)),
            "{prefix:?} {record:?} {kind:?}"
        );
        assert_eq!(
            drawn_circle(prefix, record, kind, (3, 1), &points[..]).map(|(center, _)| center),
            Some([10.0, 0.0]),
            "{prefix:?} {record:?} {kind:?}"
        );
        assert_eq!(
            drawn_circle(prefix, record, kind, (3, 2), &one_unread),
            Some(([20.0, 0.0], 5.0)),
            "{prefix:?} {record:?} {kind:?}"
        );
        assert_eq!(
            drawn_circle(prefix, record, kind, (3, 1), &one_unread),
            None,
            "{prefix:?} {record:?} {kind:?}"
        );
    }
}

#[test]
fn compact_profile_full_circle_requires_zero_center_index() {
    use crate::resolved_features::{LEGACY_EXTENDED_SKETCH_MARKER, SKETCH_MARKER};
    const PROFILE: [u8; 4] = [4, 0, 2, 0];
    let points = [[0.0, 0.0], [0.01, 0.0], [0.02, 0.0], [0.02, 0.005]];
    // +56/+58 index 9 is out of range for the zero-based 4-point roster, so
    // only compact_profile_full_circle (object_index == 9, docs/formats/sldprt.md:849)
    // can draw it — and only when +76 is 0.
    for (prefix, code, kind) in [
        (
            LEGACY_EXTENDED_SKETCH_MARKER,
            1_u32,
            SketchInputKind::LineOrCircle,
        ),
        (SKETCH_MARKER, 2_u32, SketchInputKind::Arc),
    ] {
        for (center, wanted) in [(0u16, Some(([0.0, 0.0], 20.0))), (1u16, None)] {
            let mut payload = marker_payload(prefix, 256);
            payload[17..21].copy_from_slice(&code.to_le_bytes());
            payload[23..27].copy_from_slice(&PROFILE);
            set_fields(
                &mut payload,
                "@27 u16:1 u16:1 00 00 80 bf 00 00 04 00 @48 f64:1.0 @60 u32:1 f64:-1.0 u32:1 @78 i32:-2 i32:-2 i32:-2 i32:-2",
            );
            for (at, index) in [(56, 9u16), (58, 9u16), (76, center)] {
                payload[at..at + 2].copy_from_slice(&index.to_le_bytes());
            }
            crate::test_support::sketch_records::put_marker_head(&mut payload, 104, prefix);
            let mut markers = vec![input_marker("circle", 0, kind, None)];
            for (ordinal, at) in (1_u32..).zip(points) {
                let marker = marker_at(
                    &format!("point-{ordinal}"),
                    ordinal,
                    200 + u64::from(ordinal),
                    SketchInputKind::Point,
                    Some(at),
                );
                markers.push(if ordinal == 3 {
                    marker.with_test_identity(Some(9), None)
                } else {
                    marker
                });
            }
            let (entities, _) = projected_entities(markers, payload);
            assert_eq!(
                circle_of(&entities, "circle"),
                wanted,
                "prefix={prefix:?} code={code} kind={kind:?} center={center}"
            );
        }
    }
}
