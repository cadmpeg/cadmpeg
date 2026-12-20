// SPDX-License-Identifier: Apache-2.0

use std::collections::BTreeMap;

use crate::design_read::nodes::{Node, Role};
use crate::design_read::sketches::{
    Helper, Sketch, SketchEntity, SketchGeometry, SketchGeometryDefinition,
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
    SketchInputKind, SketchInputLink, SketchInputLinks, SketchRelationKind,
};
use crate::resolved_features::sketch_lists::{
    ARC_POINTS_DO_NOT_DEFINE_CIRCLE, CURVE_RECORD_NOT_LISTED,
};
use crate::test_support::sketch_records::{
    framed_line_sketch, framed_line_sketch_with_states, sketch_record_head,
};
use cadmpeg_ir::geometry::pcurve::{PcurveNurbs, PcurveNurbsPoles};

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
    let mut marker = SketchInputEntity::new(id, "lane", ordinal, offset, kind);
    marker.feature_ref = Some("feature-native".into());
    marker.state_value = None;
    marker.coordinates_m = coordinates_m.and_then(cadmpeg_ir::units::FiniteVector::new);
    marker.links = None;
    marker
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
        SketchId::mint("synthetic:test:id#sketch").unwrap(),
        geometry,
    )
    .with_native_ref(Some(format!("marker-{id}")))
}

fn placeholder(kind: &str) -> SketchGeometry {
    SketchGeometry::native(cadmpeg_core::text::NonBlankString::new(kind).unwrap())
}

/// The entities and held marker geometry `project_marker_backed_sketches` emits
/// for `markers` of one sketch feature whose lane holds `payload`.
fn projected_entities(
    markers: Vec<SketchInputEntity>,
    payload: Vec<u8>,
) -> (Vec<SketchEntity>, HeldMarkerGeometry) {
    let (_, entities, held) = projection(markers, payload);
    (entities, held)
}

/// The sketches, entities and held marker geometry
/// `project_marker_backed_sketches` emits for `markers` of one sketch feature
/// whose lane holds `payload`.
fn projection(
    markers: Vec<SketchInputEntity>,
    payload: Vec<u8>,
) -> (Vec<Sketch>, Vec<SketchEntity>, HeldMarkerGeometry) {
    charged_projection(markers, payload, &mut Vec::new())
}

/// [`projection`] with the losses the projection charges into `losses`.
fn charged_projection(
    markers: Vec<SketchInputEntity>,
    payload: Vec<u8>,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> (Vec<Sketch>, Vec<SketchEntity>, HeldMarkerGeometry) {
    lanes_projection(&[test_lane("lane", markers, payload)], losses)
}

/// A lane `id` that holds `payload` and `markers`.
fn test_lane(id: &str, markers: Vec<SketchInputEntity>, payload: Vec<u8>) -> FeatureInputLane {
    FeatureInputLane {
        id: id.into(),
        configuration: None,
        native_payload: payload.into(),
        classes: Vec::new(),
        names: Vec::new(),
        scalars: Vec::new(),
        relation_bindings: Vec::new(),
        relation_instances: Vec::new(),
        body_selections: Vec::new(),
        edge_selections: Vec::new(),
        surface_selections: Vec::new(),
        generated_surface_identities: Vec::new(),
        references: Vec::new(),
        sketch_entities: markers,
    }
}

/// What `project_marker_backed_sketches` emits for one sketch feature over
/// `lanes`, with its losses into `losses`.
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
        id: FeatureId::mint("synthetic:test:id#feature").expect("identity grammar"),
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
fn a_line_or_circle_marker_without_coordinates_keeps_its_role_and_identity() {
    let (mut entities, held) = projected_entities(
        vec![
            input_marker("point", 0, SketchInputKind::Point, Some([0.001, 0.002])),
            input_marker("curve", 1, SketchInputKind::LineOrCircle, None),
        ],
        vec![0],
    );
    let curve = entities
        .iter()
        .position(|entity| entity.native_ref.as_deref() == Some("curve"))
        .expect("the unread curve marker is projected");
    let ids_before = entities
        .iter()
        .map(|entity| entity.id().clone())
        .collect::<Vec<_>>();

    let mut losses = Vec::new();
    finalize_unread_marker_entities(&mut entities, held, &mut losses);

    assert_eq!(
        entities
            .iter()
            .map(|entity| entity.id().clone())
            .collect::<Vec<_>>(),
        ids_before,
        "relations reference entities by id, so every id survives"
    );
    assert!(entities
        .iter()
        .filter_map(native_kind)
        .all(|kind| !kind.starts_with("sldprt:marker-geometry:")));
    assert_eq!(
        native_kind(&entities[curve]),
        Some("sldprt:line-or-circle-handle")
    );
    assert_eq!(
        entities[curve].helper,
        Some(Helper::Unlisted),
        "a curve handle whose slot holds no curve record states no curve of the sketch"
    );
    assert!(
        losses.is_empty(),
        "the handle states no curve, so the sketch leaves it out with its helpers: {losses:?}"
    );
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

/// A geometry-locus arc record with its center, start and end stored inline
/// (the direct-center layout), coordinates in metres.
pub(super) fn inline_arc_record(center: [f64; 2], start: [f64; 2], end: [f64; 2]) -> Vec<u8> {
    let prefix = super::super::LEGACY_EXTENDED_SKETCH_MARKER;
    let mut payload = vec![0; 138 + prefix.len()];
    payload[..prefix.len()].copy_from_slice(prefix);
    payload[5..13].fill(0xff);
    payload[13..17].copy_from_slice(&[0x00, 0x00, 0x80, 0xbf]);
    payload[17..21].copy_from_slice(&2u32.to_le_bytes());
    payload[23..29].copy_from_slice(&[0x05, 0x00, 0x01, 0x00, 0x01, 0x00]);
    payload[31..39].copy_from_slice(&[0x00, 0x00, 0x80, 0xbf, 0x00, 0x00, 0x04, 0x00]);
    payload[48..56].copy_from_slice(&1.0f64.to_le_bytes());
    payload[56..58].copy_from_slice(&[0x12, 0x00]);
    for (offset, [u, v]) in [(58, center), (88, start), (104, end)] {
        payload[offset..offset + 8].copy_from_slice(&u.to_le_bytes());
        payload[offset + 8..offset + 16].copy_from_slice(&v.to_le_bytes());
    }
    payload[74..76].copy_from_slice(&11u16.to_le_bytes());
    payload[84..88].copy_from_slice(&1u32.to_le_bytes());
    payload[124..128].copy_from_slice(&7u32.to_le_bytes());
    payload[128..134].copy_from_slice(&[0x00, 0x00, 0x02, 0x00, 0x00, 0x00]);
    payload[134..138].copy_from_slice(&5u32.to_le_bytes());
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

    // The end lies 1e-12 mm from the start: distinct when read, one point at
    // the sketch quantum, so center and endpoints define no minor arc.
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

    // The sketch's curve lists hold no curve at the handle's slot, so the
    // handle states no curve of the sketch and its entity leaves with the
    // helpers.
    assert_eq!(
        held.unresolved_reasons.get("arc").copied(),
        Some(CURVE_RECORD_NOT_LISTED)
    );

    // A slot whose record is listed and whose points define no minor arc: the
    // handle keeps its marker role and charges. The verdict is an input of
    // `finalize_unread_marker_entities`.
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

/// A placeholder that takes held `sgSketch` record geometry charges the
/// losses held with it.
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

/// A placeholder whose marker has held `sgSketch` record geometry in its
/// sketch takes that geometry and the record's construction mark and charges
/// no loss; the same marker in another sketch keeps its role and its loss.
#[test]
fn a_placeholder_with_held_record_geometry_takes_it_without_a_loss() {
    let line = SketchGeometry::try_from(SketchGeometryDefinition::Line {
        start: Point2::new(0.0, 0.0),
        end: Point2::new(1.0, 0.0),
    })
    .unwrap();
    let read = entity("read", placeholder("sldprt:marker-geometry:1"));
    let mut other_sketch = entity("read", placeholder("sldprt:marker-geometry:1"));
    other_sketch.sketch = SketchId::mint("synthetic:test:id#other-sketch").unwrap();
    let mut held = HeldMarkerGeometry::default();
    held.listed.insert(
        (read.sketch.clone(), "marker-read".to_owned()),
        HeldListedEntity::new(
            ListedEntity {
                geometry: line.clone(),
                endpoints: None,
                center: None,
                construction: Some(true),
                outside_profile: false,
            },
            |_| None,
            Vec::new(),
        ),
    );
    let mut entities = vec![read, other_sketch];
    let mut losses = Vec::new();
    finalize_unread_marker_entities(&mut entities, held, &mut losses);
    assert_eq!(entities[0].geometry, line);
    assert!(entities[0].construction);
    assert_eq!(
        native_kind(&entities[1]),
        Some("sldprt:line-or-circle-handle")
    );
    assert_eq!(losses.len(), 1);
}

/// A placeholder that takes the held geometry of a curve record of state `0`
/// is handed on as a curve outside its sketch's profile.
#[test]
fn a_placeholder_with_held_state_zero_record_geometry_is_outside_the_profile() {
    let line = SketchGeometry::try_from(SketchGeometryDefinition::Line {
        start: Point2::new(0.0, 0.0),
        end: Point2::new(1.0, 0.0),
    })
    .unwrap();
    let read = entity("read", placeholder("sldprt:marker-geometry:1"));
    let id = read.id().clone();
    let mut held = HeldMarkerGeometry::default();
    held.listed.insert(
        (read.sketch.clone(), "marker-read".to_owned()),
        HeldListedEntity::new(
            ListedEntity {
                geometry: line,
                endpoints: None,
                center: None,
                construction: Some(false),
                outside_profile: true,
            },
            |_| None,
            Vec::new(),
        ),
    );
    let mut entities = vec![read];
    let finalized = finalize_unread_marker_entities(&mut entities, held, &mut Vec::new());
    assert_eq!(
        finalized.outside_profile,
        std::collections::HashSet::from([id])
    );
}

/// Agreement, in sketch millimetres, of an arc with its point records.
const EPS_TEST_MM: f64 = 1.0e-9;

/// The point record coordinates, in metres, of [`sensed_arc_sketch`].
const SENSED_ARC_POINTS: [[f64; 2]; 3] = [[0.0, 0.0], [0.01, 0.0], [0.0, 0.01]];

/// A lane payload holding one `sgSketch` object: the point records of
/// [`SENSED_ARC_POINTS`] and a counterclockwise arc record from point 1 to
/// point 2 about point 0. Returns the payload, the point record offsets and
/// the arc record offset.
fn sensed_arc_sketch() -> (Vec<u8>, [u64; 3], u64) {
    let offset = |payload: &Vec<u8>| u64::try_from(payload.len()).unwrap();
    let mut payload = vec![0; 7];
    payload.extend_from_slice(&3u32.to_le_bytes());
    payload.extend_from_slice(&[0; 6]);
    payload.extend_from_slice(&1u32.to_le_bytes());
    let mut points = [0; 3];
    for (slot, [u, v]) in points.iter_mut().zip(SENSED_ARC_POINTS) {
        *slot = offset(&payload);
        sketch_record_head(&mut payload);
        payload.extend_from_slice(&0x1eu16.to_le_bytes());
        payload.extend_from_slice(&u.to_le_bytes());
        payload.extend_from_slice(&v.to_le_bytes());
        payload.extend_from_slice(&[0; 10]);
        payload.extend_from_slice(&(-2i32).to_le_bytes());
        payload.extend_from_slice(&[0; 46]);
    }
    payload.extend_from_slice(&0u32.to_le_bytes());
    let arc = offset(&payload);
    sketch_record_head(&mut payload);
    let state = usize::try_from(arc).unwrap() + 29;
    payload[state..state + 2].copy_from_slice(&1u16.to_le_bytes());
    payload.extend_from_slice(&1u16.to_le_bytes());
    payload.extend_from_slice(&2u16.to_le_bytes());
    payload.extend_from_slice(&1u32.to_le_bytes());
    payload.extend_from_slice(&(-1.0f64).to_le_bytes());
    payload.extend_from_slice(&1i32.to_le_bytes());
    payload.extend_from_slice(&0u16.to_le_bytes());
    for _ in 0..4 {
        payload.extend_from_slice(&(-2i32).to_le_bytes());
    }
    payload.extend_from_slice(&[0; 10]);
    (payload, points, arc)
}

/// The entities and losses of [`sensed_arc_sketch`] with point markers `p0`,
/// `p1` and `p2` on its point records and a line-or-circle marker `curve` on
/// its arc record, linked to the two named point markers.
fn sensed_arc_projection(
    endpoints: [&str; 2],
    selector: u16,
    sense: i32,
) -> (Vec<SketchEntity>, Vec<cadmpeg_ir::report::loss::LossNote>) {
    let (mut payload, points, arc) = sensed_arc_sketch();
    let arc_offset = usize::try_from(arc).unwrap();
    let selector_at = arc_offset + crate::layout::sketch_record_head::SELECTOR;
    payload[selector_at..selector_at + 2].copy_from_slice(&selector.to_le_bytes());
    let sense_at = arc_offset + crate::layout::sketch_arc_record::SENSE;
    payload[sense_at..sense_at + 4].copy_from_slice(&sense.to_le_bytes());
    let mut markers = Vec::new();
    for (ordinal, ((id, offset), coordinates)) in ["p0", "p1", "p2"]
        .into_iter()
        .zip(points)
        .zip(SENSED_ARC_POINTS)
        .enumerate()
    {
        markers.push(marker_at(
            id,
            u32::try_from(ordinal).unwrap(),
            offset,
            SketchInputKind::Point,
            Some(coordinates),
        ));
    }
    let mut curve = marker_at("curve", 3, arc, SketchInputKind::LineOrCircle, None);
    curve.links = SketchInputLinks::new(
        4,
        endpoints
            .into_iter()
            .map(|entity_ref| SketchInputLink {
                local_id: 0,
                entity_ref: entity_ref.into(),
            })
            .collect(),
    );
    markers.push(curve);
    let (mut entities, held) = projected_entities(markers, payload);
    let mut losses = Vec::new();
    finalize_unread_marker_entities(&mut entities, held, &mut losses);
    (entities, losses)
}

fn marker_entity<'a>(entities: &'a [SketchEntity], marker: &str) -> &'a SketchEntity {
    entities
        .iter()
        .find(|entity| entity.native_ref.as_deref() == Some(marker))
        .unwrap_or_else(|| panic!("marker {marker} is projected"))
}

/// A curve marker whose `sgSketch` record is an arc takes that arc, between
/// the point records at the record's positions, whatever endpoints its marker
/// links name.
#[test]
fn a_curve_marker_takes_the_arc_of_its_record() {
    for links in [["p1", "p2"], ["p0", "p1"]] {
        a_curve_marker_takes_the_arc_of_its_record_with_links(links);
    }
}

fn a_curve_marker_takes_the_arc_of_its_record_with_links(links: [&str; 2]) {
    let (entities, losses) = sensed_arc_projection(links, 68, 1);
    let position = |marker: &str| match marker_entity(&entities, marker).geometry.definition() {
        SketchGeometryDefinition::Point { position } => position.get(),
        other => panic!("marker {marker} is not a point: {other:?}"),
    };
    let (center, end) = (position("p0"), position("p2"));
    let SketchGeometryDefinition::Arc {
        center: arc_center,
        radius,
        ..
    } = marker_entity(&entities, "curve").geometry.definition()
    else {
        panic!("the sensed record replaces the line with its arc");
    };
    let arc_center = arc_center.get();
    assert!((arc_center.u - center.u).hypot(arc_center.v - center.v) < EPS_TEST_MM);
    assert!((radius.get() - (end.u - center.u).hypot(end.v - center.v)).abs() < EPS_TEST_MM);
    assert_eq!(
        marker_entity(&entities, "curve").endpoint_refs,
        ["p1", "p2"]
    );
    assert!(losses.is_empty(), "{losses:?}");
}

/// A 460 x 60 mm box whose point records are listed corner by corner and
/// whose curve records join them edge by edge, with a construction diagonal
/// (selector `12`). Two point markers carry the curve code `1` at +17, one
/// curve marker the point code `0`: the record, not the marker code, decides.
/// No marker stands on the last edge's record; it is read all the same. The
/// four edges form one closed chain through the corner markers, and the
/// diagonal is construction.
#[test]
fn a_framed_box_projects_the_rectangle_of_its_records() {
    let corners = [[0.0, 0.0], [0.46, 0.06], [0.0, 0.06], [0.46, 0.0]];
    let (payload, points, lines) = framed_line_sketch(
        &corners,
        &[(0, 3, 4), (0, 2, 4), (2, 1, 4), (3, 1, 4), (0, 1, 12)],
    );
    let mut markers = Vec::new();
    for (index, (offset, coordinates)) in points.iter().zip(corners).enumerate() {
        let kind = if index < 2 {
            SketchInputKind::Point
        } else {
            SketchInputKind::LineOrCircle
        };
        markers.push(marker_at(
            &format!("corner{index}"),
            u32::try_from(index).unwrap(),
            *offset,
            kind,
            Some(coordinates),
        ));
    }
    for (index, offset) in lines.iter().enumerate() {
        if index == 3 {
            continue;
        }
        let kind = if index == 0 {
            SketchInputKind::Point
        } else {
            SketchInputKind::LineOrCircle
        };
        markers.push(marker_at(
            &format!("edge{index}"),
            u32::try_from(4 + index).unwrap(),
            *offset,
            kind,
            None,
        ));
    }
    let (entities, _) = projected_entities(markers, payload);
    for index in 0..4 {
        assert!(matches!(
            marker_entity(&entities, &format!("corner{index}"))
                .geometry
                .definition(),
            SketchGeometryDefinition::Point { .. }
        ));
    }
    let mut incidence = BTreeMap::<String, usize>::new();
    for index in 0..4 {
        let edge = if index == 3 {
            entities
                .iter()
                .find(|entity| {
                    entity
                        .id()
                        .as_str()
                        .ends_with(&format!(":record:{}", lines[3]))
                })
                .expect("the unmarked edge record is read")
        } else {
            marker_entity(&entities, &format!("edge{index}"))
        };
        let SketchGeometryDefinition::Line { start, end } = *edge.geometry.definition() else {
            panic!("edge {index} is a line: {:?}", edge.geometry);
        };
        let (start, end) = (start.get(), end.get());
        assert!(
            (start.u - end.u).abs() < EPS_TEST_MM || (start.v - end.v).abs() < EPS_TEST_MM,
            "edge {index} runs along an axis: {start:?} {end:?}"
        );
        assert!(!edge.construction);
        for endpoint in &edge.endpoint_refs {
            *incidence.entry(endpoint.clone()).or_default() += 1;
        }
    }
    assert_eq!(
        incidence,
        (0..4)
            .map(|index| (format!("corner{index}"), 2))
            .collect::<BTreeMap<_, _>>()
    );
    assert!(marker_entity(&entities, "edge4").construction);
}

/// A line that a later reading gives a marker whose curve record states
/// another form charges one loss naming the entity and the form; a line whose
/// marker has no such record, or that an earlier finalize pass charged,
/// charges none.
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
    assert!(loss.message.contains(entities[1].id().as_str()));
    assert!(loss.message.contains("does not compare the record"));
}

/// The corners, in metres, of a 10 mm square.
const SQUARE: [[f64; 2]; 4] = [[0.0, 0.0], [0.01, 0.0], [0.01, 0.01], [0.0, 0.01]];

/// Point markers `corner0` to `corner3` on the point records at `points`.
fn corner_markers(points: &[u64]) -> Vec<SketchInputEntity> {
    points
        .iter()
        .zip(SQUARE)
        .enumerate()
        .map(|(index, (offset, coordinates))| {
            marker_at(
                &format!("corner{index}"),
                u32::try_from(index).unwrap(),
                *offset,
                SketchInputKind::Point,
                Some(coordinates),
            )
        })
        .collect()
}

/// The entity read from the unmarked curve record at `offset`.
fn record_entity(entities: &[SketchEntity], offset: u64) -> &SketchEntity {
    entities
        .iter()
        .find(|entity| entity.id().as_str().ends_with(&format!(":record:{offset}")))
        .unwrap_or_else(|| panic!("the record at {offset} is read"))
}

/// A square of profile lines (state `1`) and a diagonal of state `0` with
/// the profile selector `4`: the diagonal is read as a line of the sketch,
/// not construction, and the profile is the square alone.
#[test]
fn a_line_of_state_zero_is_read_and_joins_no_profile() {
    let (payload, points, lines) = framed_line_sketch_with_states(
        &SQUARE,
        &[
            (0, 1, 4, 1),
            (1, 2, 4, 1),
            (2, 3, 4, 1),
            (3, 0, 4, 1),
            (0, 2, 4, 0),
        ],
    );
    let (sketches, entities, _) = projection(corner_markers(&points), payload);
    let [sketch] = sketches.as_slice() else {
        panic!("one sketch: {sketches:?}");
    };
    let diagonal = record_entity(&entities, lines[4]);
    assert!(matches!(
        diagonal.geometry.definition(),
        SketchGeometryDefinition::Line { .. }
    ));
    assert!(!diagonal.construction);
    assert!(diagonal.construction_read());
    let profiles = sketch.profiles.iter().collect::<Vec<_>>();
    let [profile] = profiles.as_slice() else {
        panic!("one profile: {profiles:?}");
    };
    let mut members = profile
        .iter()
        .map(|entity_use| entity_use.entity.clone())
        .collect::<Vec<_>>();
    members.sort();
    let mut sides = lines[..4]
        .iter()
        .map(|&offset| record_entity(&entities, offset).id().clone())
        .collect::<Vec<_>>();
    sides.sort();
    assert_eq!(members, sides);
}

/// A packed selector-5 line inside a closed profile is not a loop member.
/// `state_at_52` is the u32 at marker +52. Where the projection emits the
/// line, a solid extrude leaves it out and charges
/// `design.sketch-helper-left-out`.
fn assert_packed_selector_five_line_is_absent(state_at_52: u32) {
    let (mut payload, points, lines) =
        framed_line_sketch(&SQUARE, &[(0, 1, 4), (1, 2, 4), (2, 3, 4), (3, 0, 4)]);
    let packed = u64::try_from(payload.len()).unwrap();
    let at = payload.len();
    payload.resize(at + 76 + 5, 0);
    payload[at..at + 5].copy_from_slice(&[0xff, 0xff, 0x07, 0x00, 0x01]);
    payload[at + 5..at + 13].fill(0xff);
    payload[at + 19..at + 25].copy_from_slice(&[0x04, 0x00, 0x02, 0x00, 0x01, 0x00]);
    payload[at + 29] = 5;
    payload[at + 40..at + 48].copy_from_slice(&1.0f64.to_le_bytes());
    payload[at + 48..at + 50].copy_from_slice(&0u16.to_le_bytes());
    payload[at + 50..at + 52].copy_from_slice(&2u16.to_le_bytes());
    payload[at + 52..at + 56].copy_from_slice(&state_at_52.to_le_bytes());
    payload[at + 56..at + 64].copy_from_slice(&(-1.0f64).to_le_bytes());
    payload[at + 66..at + 68].copy_from_slice(&1u16.to_le_bytes());
    payload[at + 72..at + 76].copy_from_slice(&3u32.to_le_bytes());
    payload[at + 76..].copy_from_slice(&[0xff, 0xff, 0x07, 0x00, 0x01]);
    let mut markers = corner_markers(&points);
    markers.push(marker_at(
        "packed",
        4,
        packed,
        SketchInputKind::LineOrCircle,
        None,
    ));
    let (sketches, entities, _) = projection(markers, payload);
    let [sketch] = sketches.as_slice() else {
        panic!("one sketch: {sketches:?}");
    };
    let profiles = sketch.profiles.iter().collect::<Vec<_>>();
    let [profile] = profiles.as_slice() else {
        panic!("one profile: {profiles:?}");
    };
    let mut members = profile
        .iter()
        .map(|entity_use| entity_use.entity.clone())
        .collect::<Vec<_>>();
    members.sort();
    let mut sides = lines
        .iter()
        .map(|&offset| record_entity(&entities, offset).id().clone())
        .collect::<Vec<_>>();
    sides.sort();
    assert_eq!(members, sides);
    let packed_entity = entities
        .iter()
        .find(|entity| entity.native_ref.as_deref() == Some("packed"))
        .expect("the selector-5 line is projected");
    assert_eq!(packed_entity.helper, Some(Helper::Stated));
    assert!(!members.contains(packed_entity.id()));
    let (remaining, picks, note) =
        crate::design_v11::solid_extrude_leaves_unprofiled_helpers(sketch, &entities);
    assert!(!remaining.contains(packed_entity.id()));
    let mut picks = picks;
    picks.sort();
    assert_eq!(picks, sides);
    let note = note.expect("a projected helper leaves the extrude");
    assert_eq!(note.code, SldprtLossCode::DesignSketchHelperLeftOut.kind());
}

/// Selector-5 with u32 `0` at marker +52 stays out of the closed profile.
#[test]
fn a_packed_selector_five_line_is_absent_from_a_closed_extrude() {
    assert_packed_selector_five_line_is_absent(0);
}

/// The same selector-5 helper with u32 `1` at marker +52 is still not a
/// profile member. A solid extrude leaves it out and charges
/// `design.sketch-helper-left-out`.
#[test]
fn a_packed_selector_five_line_of_profile_state_is_absent_from_a_closed_extrude() {
    assert_packed_selector_five_line_is_absent(1);
}

/// A marker that the marker layouts skip, here one whose u32 at +17 holds a
/// relation code, is admitted when its record is a curve record that reads,
/// and takes the record's line.
#[test]
fn a_skipped_marker_whose_curve_record_reads_takes_the_record_line() {
    let (payload, points, lines) =
        framed_line_sketch(&SQUARE, &[(0, 1, 4), (1, 2, 4), (2, 3, 4), (3, 0, 4)]);
    let mut markers = corner_markers(&points);
    markers.push(marker_at(
        "side",
        4,
        lines[1],
        SketchInputKind::Relation(SketchRelationKind::Vertical),
        None,
    ));
    let (entities, _) = projected_entities(markers, payload);
    let side = marker_entity(&entities, "side");
    let SketchGeometryDefinition::Line { start, end } = *side.geometry.definition() else {
        panic!("the side is a line: {:?}", side.geometry);
    };
    let (start, end) = (start.get(), end.get());
    assert!((start.u - end.u).abs() < EPS_TEST_MM);
    assert!(((start.v - end.v).abs() - 10.0).abs() < EPS_TEST_MM);
    assert_eq!(side.endpoint_refs, ["corner1", "corner2"]);
}

/// A marker that the marker layouts skip, admitted because its record reads,
/// whose record then gives no entity in the sketch, here a point record
/// beyond the integer grid of the sketch's marker transform, gives no entity
/// and charges one loss naming the sketch and the marker.
#[test]
fn a_skipped_marker_whose_record_then_gives_no_entity_is_named() {
    let mut corners = SQUARE.to_vec();
    corners.push([1.0e9, 0.0]);
    let (payload, points, _) =
        framed_line_sketch(&corners, &[(0, 1, 4), (1, 2, 4), (2, 3, 4), (3, 0, 4)]);
    let mut markers = corner_markers(&points);
    markers.push(marker_at(
        "far",
        4,
        points[4],
        SketchInputKind::Relation(SketchRelationKind::Vertical),
        None,
    ));
    let (sketches, mut entities, held) = projection(markers, payload);
    let [sketch] = sketches.as_slice() else {
        panic!("one sketch: {sketches:?}");
    };
    assert!(entities
        .iter()
        .all(|entity| entity.native_ref.as_deref() != Some("far")));
    let mut losses = Vec::new();
    finalize_unread_marker_entities(&mut entities, held, &mut losses);
    let unread = losses
        .iter()
        .filter(|loss| loss.code == SldprtLossCode::SketchMarkerRecordUnread.kind())
        .collect::<Vec<_>>();
    let [loss] = unread.as_slice() else {
        panic!("one unread marker: {losses:?}");
    };
    assert!(loss.message.contains(sketch.id.as_str()));
    assert!(loss.message.contains("marker far,"));
    assert!(loss.message.contains("no point or curve"));
}

/// `docs/formats/sldprt.md` §2.3: the entity list confirms that a curve record
/// on locus `05 00 01 00` places its ends and centre by point-record position,
/// so the projection of such a record charges nothing.
#[test]
fn geometry_locus_arc_projection_charges_nothing() {
    for end in [1u16, 2] {
        let (mut payload, points, arc) = sensed_arc_sketch();
        let offset = usize::try_from(arc).unwrap();
        payload[offset + 23..offset + 27].copy_from_slice(&[5, 0, 1, 0]);
        payload[offset + 66..offset + 68].copy_from_slice(&end.to_le_bytes());
        let mut markers = Vec::new();
        for (ordinal, ((id, offset), coordinates)) in ["p0", "p1", "p2"]
            .into_iter()
            .zip(points)
            .zip(SENSED_ARC_POINTS)
            .enumerate()
        {
            markers.push(marker_at(
                id,
                u32::try_from(ordinal).unwrap(),
                offset,
                SketchInputKind::Point,
                Some(coordinates),
            ));
        }
        markers.push(marker_at(
            "curve",
            3,
            arc,
            SketchInputKind::LineOrCircle,
            None,
        ));
        let (mut entities, held) = projected_entities(markers, payload);
        let mut losses = Vec::new();
        finalize_unread_marker_entities(&mut entities, held, &mut losses);
        let geometry = marker_entity(&entities, "curve").geometry.definition();
        assert!(matches!(
            (end, geometry),
            (1, SketchGeometryDefinition::Circle { .. })
                | (2, SketchGeometryDefinition::Arc { .. })
        ));
        assert!(losses.is_empty(), "{losses:?}");
    }
}

#[test]
fn a_roster_curve_precedes_marker_links_and_keeps_its_clockwise_sense() {
    let (entities, losses) = sensed_arc_projection(["p0", "p1"], 12, -1);
    let curve = marker_entity(&entities, "curve");
    let SketchGeometryDefinition::Arc {
        radius,
        start_angle,
        end_angle,
        ..
    } = curve.geometry.definition()
    else {
        panic!("the roster record gives its arc before the linked chord");
    };
    assert!(curve.construction);
    assert!((radius.get() - 10.0).abs() < EPS_TEST_MM);
    assert!(
        (end_angle.get() - start_angle.get() - 3.0 * std::f64::consts::FRAC_PI_2).abs()
            < super::super::SKETCH_ANGLE_TOLERANCE
    );
    assert!(losses.is_empty(), "{losses:?}");
}

#[test]
fn state_zero_inner_loop_stays_ordinary_and_outside_the_solid_profile() {
    use cadmpeg_ir::design::selection::{PickTarget, Picks};

    let coordinates = [
        SQUARE[0],
        SQUARE[1],
        SQUARE[2],
        SQUARE[3],
        [0.002, 0.002],
        [0.008, 0.002],
        [0.008, 0.008],
        [0.002, 0.008],
    ];
    let (payload, points, lines) = framed_line_sketch_with_states(
        &coordinates,
        &[
            (0, 1, 4, 1),
            (1, 2, 4, 1),
            (2, 3, 4, 1),
            (3, 0, 4, 1),
            (4, 5, 4, 0),
            (5, 6, 4, 0),
            (6, 7, 4, 0),
            (7, 4, 4, 0),
        ],
    );
    let markers = points
        .iter()
        .zip(coordinates)
        .enumerate()
        .map(|(index, (&offset, point))| {
            marker_at(
                &format!("corner{index}"),
                u32::try_from(index).unwrap(),
                offset,
                SketchInputKind::Point,
                Some(point),
            )
        })
        .collect();
    let (mut sketches, mut entities, held) = projection(markers, payload);
    let finalized = finalize_unread_marker_entities(&mut entities, held, &mut Vec::new());
    let inner = lines[4..]
        .iter()
        .map(|&offset| record_entity(&entities, offset).id().clone())
        .collect::<Vec<_>>();
    assert!(inner
        .iter()
        .all(|id| finalized.outside_profile.contains(id)));
    let point = entities
        .iter()
        .find(|entity| entity.native_ref.as_deref() == Some("corner0"))
        .expect("listed point");
    assert!(matches!(
        point.geometry.definition(),
        SketchGeometryDefinition::Point { .. }
    ));
    assert!(!point.construction_read());
    let point_id = point.id().clone();

    let (mut ir, mut read) = crate::design_v11::tests::state_zero::read_fixture(10.0);
    read.sketches[0].profiles = std::mem::take(&mut sketches[0].profiles);
    let expected = read.sketches[0]
        .profiles
        .iter()
        .next()
        .unwrap()
        .iter()
        .map(|usage| usage.entity.clone())
        .collect::<Vec<_>>();
    assert_eq!(read.sketches[0].profiles.len(), 1);
    for entity in &mut entities {
        entity.sketch = read.sketches[0].id.clone();
    }
    read.sketch_entities = entities;
    read.sketch_constraints.clear();
    let extrude = crate::design_v11::tests::state_zero::project_extrude(
        &mut ir,
        &read,
        &finalized.outside_profile,
    );
    let Picks::Named(picks) = &extrude.profile.picks else {
        panic!("a named solid profile")
    };
    let [pick] = picks.as_slice() else {
        panic!("one closed region")
    };
    let PickTarget::SketchRegion { sketch, region } = &pick.target else {
        panic!("the outer loop is selected")
    };
    assert_eq!(sketch, &read.sketches[0].id);
    assert_eq!(
        region
            .outer
            .iter()
            .map(|usage| usage.entity.clone())
            .collect::<Vec<_>>(),
        expected
    );
    assert!(region.holes.is_empty());
    for id in &inner {
        let entity = ir
            .design
            .sketch_entities
            .iter()
            .find(|entity| &entity.id == id)
            .unwrap();
        assert_eq!(entity.construction, Some(false));
    }
    assert_eq!(
        ir.design
            .sketch_entities
            .iter()
            .find(|entity| entity.id == point_id)
            .unwrap()
            .construction,
        None
    );
    crate::design_v11::tests::assert_no_design_findings(&ir);
}

/// A sketch feature that no sketch binds reads its eight open drawn lines
/// and their points. The feature bound to a profile-stream sketch is
/// `stream_reading_tests::an_open_drawn_line_is_retained_beside_a_bound_stream_profile`.
#[test]
fn an_unbound_sketch_feature_reads_eight_open_drawn_lines() {
    let points = (0..9)
        .map(|index| [f64::from(index), 0.0])
        .collect::<Vec<_>>();
    let lines = (0..8)
        .map(|index| (index, index + 1, 4))
        .collect::<Vec<_>>();
    let (payload, point_offsets, line_offsets) = framed_line_sketch(&points, &lines);
    let mut markers = Vec::new();
    for (index, (&offset, &coordinates)) in point_offsets.iter().zip(&points).enumerate() {
        markers.push(marker_at(
            &format!("synthetic:test:id#point-{index}"),
            u32::try_from(index).unwrap(),
            offset,
            SketchInputKind::Point,
            Some(coordinates),
        ));
    }
    for (index, &offset) in line_offsets.iter().enumerate() {
        markers.push(marker_at(
            &format!("synthetic:test:id#line-{index}"),
            u32::try_from(index + points.len()).unwrap(),
            offset,
            SketchInputKind::LineOrCircle,
            None,
        ));
    }
    let (sketches, entities, _) = projection(markers, payload);
    assert_eq!(sketches.len(), 1);
    assert!(sketches[0].profiles.is_empty());
    assert_eq!(entities.len(), 17);
    assert_eq!(
        entities
            .iter()
            .filter(|entity| matches!(
                entity.geometry.definition(),
                SketchGeometryDefinition::Line { .. }
            ))
            .count(),
        8
    );
    assert!(entities.iter().all(|entity| entity.native_ref.is_some()));
}

#[test]
fn a_text_origin_keeps_the_sketch_and_its_local_point_without_placement() {
    let mut payload = [0.0_f64, 0.0, 0.0, 1.0, 0.0, 0.0, -1.0, 0.0]
        .into_iter()
        .flat_map(f64::to_le_bytes)
        .collect::<Vec<_>>();
    payload.extend_from_slice(&[0; 18]);
    payload[1..5].copy_from_slice(&[0xff, 0xfe, 0xff, 4]);
    for (index, unit) in "Axis".encode_utf16().enumerate() {
        payload[5 + index * 2..7 + index * 2].copy_from_slice(&unit.to_le_bytes());
    }
    let (sketches, entities, _) = projection(
        vec![input_marker(
            "point",
            0,
            SketchInputKind::Point,
            Some([0.001, 0.002]),
        )],
        payload,
    );
    assert_eq!(sketches.len(), 1);
    assert!(sketches[0].resolved_placement().is_none());
    assert_eq!(entities.len(), 1);
    let SketchGeometryDefinition::Point { position } = entities[0].geometry.definition() else {
        panic!("the point marker keeps its geometry");
    };
    assert_eq!(*position, Point2::new(1.0, 2.0));
}

/// The quadratic spline from (0, 0) to (20, 0) mm whose middle control
/// point is (10, 20) mm.
fn spline_geometry() -> SketchGeometry {
    let points = [[0.0, 0.0], [10.0, 20.0], [20.0, 0.0]]
        .map(|[u, v]| Point2::new(u, v))
        .to_vec();
    SketchGeometry::nurbs(
        PcurveNurbs::new(
            2,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            PcurveNurbsPoles::Polynomial { points },
            false,
        )
        .unwrap(),
    )
}

fn line_geometry(start: [f64; 2], end: [f64; 2]) -> SketchGeometry {
    SketchGeometry::try_from(SketchGeometryDefinition::Line {
        start: Point2::new(start[0], start[1]),
        end: Point2::new(end[0], end[1]),
    })
    .unwrap()
}

/// The first and last control points of a clamped curve, or the ends of a
/// line.
fn ends_of(geometry: &SketchGeometry) -> [Point2; 2] {
    match geometry.definition() {
        SketchGeometryDefinition::Line { start, end } => [start.get(), end.get()],
        SketchGeometryDefinition::Nurbs { curve } => {
            let poles = curve.control_points();
            [poles[0].get(), poles[poles.len() - 1].get()]
        }
        other => panic!("no ends for {other:?}"),
    }
}

/// `docs/formats/sldprt.md` §2: a marker takes its geometry from its curve
/// record ahead of the other readings. A line that a later reading gives a
/// marker whose record is a spline that reads gives way to the spline where
/// the line joins the spline's endpoint point records, with no loss. A line
/// that runs from the spline's end to its start takes the spline reversed
/// and keeps its own end records, so that the triangle loop the line closed
/// still closes. A line between other points stays and charges
/// `sketch.arc-record-conflict`.
#[test]
fn a_spline_record_that_reads_replaces_the_line_between_its_ends() {
    let mut joined = entity("joined", line_geometry([20.0, 0.0], [0.0, 0.0]));
    joined.endpoint_refs = vec!["point-30".into(), "point-10".into()];
    let mut entities = vec![
        joined,
        entity("apart", line_geometry([0.0, 0.0], [30.0, 0.0])),
        entity("leg-a", line_geometry([0.0, 0.0], [10.0, -10.0])),
        entity("leg-b", line_geometry([10.0, -10.0], [20.0, 0.0])),
    ];
    let mut held = HeldMarkerGeometry::default();
    for marker in ["marker-joined", "marker-apart"] {
        let record = ListedEntity {
            geometry: spline_geometry(),
            endpoints: Some([10, 30]),
            center: None,
            construction: Some(false),
            outside_profile: false,
        };
        let spline =
            HeldListedEntity::new(record, |offset| Some(format!("point-{offset}")), Vec::new());
        let ends = [Point2::new(0.0, 0.0), Point2::new(20.0, 0.0)];
        held.splines.insert(marker.into(), (spline, ends));
        held.unchecked
            .insert(marker.into(), ChordConflict::Unchecked);
    }
    let mut losses = Vec::new();
    finalize_unread_marker_entities(&mut entities, held, &mut losses);

    assert!(matches!(
        entities[0].geometry.definition(),
        SketchGeometryDefinition::Nurbs { .. }
    ));
    assert_eq!(entities[0].endpoint_refs, ["point-30", "point-10"]);
    let loop_ends = [0, 2, 3].map(|index| ends_of(&entities[index].geometry));
    for (index, [_, end]) in loop_ends.iter().enumerate() {
        let next = loop_ends[(index + 1) % loop_ends.len()][0];
        assert!(
            (end.u - next.u).hypot(end.v - next.v) <= 1.0e-12,
            "the loop breaks after use {index}: {loop_ends:?}"
        );
    }
    assert!(matches!(
        entities[1].geometry.definition(),
        SketchGeometryDefinition::Line { .. }
    ));
    assert_eq!(losses.len(), 1, "{losses:?}");
    assert_eq!(
        losses[0].code,
        SldprtLossCode::SketchArcRecordConflict.kind()
    );
    assert!(losses[0].message.contains("marker-apart"));
}

/// The marker pass reads a marker on a spline record that reads as the
/// spline, and holds for that marker the spline with its ends in the
/// marker sketch's millimetres and its end records in the lane's marker-id
/// scheme. Finalize then gives that spline to a line that a later reading
/// leaves on the marker between those ends.
#[test]
fn the_marker_pass_holds_the_spline_of_a_spline_marker() {
    let (payload, points, spline) = framed_spline_sketch();
    let mut markers = points
        .iter()
        .zip([[0.0, 0.0], [0.01, 0.01], [0.02, 0.0]])
        .enumerate()
        .map(|(index, (&offset, coordinates))| {
            marker_at(
                &format!("synthetic:test:id#point-{index}"),
                u32::try_from(index).unwrap(),
                u64::try_from(offset).unwrap(),
                SketchInputKind::Point,
                Some(coordinates),
            )
        })
        .collect::<Vec<_>>();
    let spline_marker = "synthetic:test:id#spline";
    markers.push(marker_at(
        spline_marker,
        3,
        u64::try_from(spline).unwrap(),
        SketchInputKind::LineOrCircle,
        None,
    ));
    let (_, mut entities, held) = projection(markers, payload);
    let read = entities
        .iter()
        .find(|entity| entity.native_ref.as_deref() == Some(spline_marker))
        .expect("the spline marker is projected");
    assert!(matches!(
        read.geometry.definition(),
        SketchGeometryDefinition::Nurbs { .. }
    ));
    let (spline_read, ends) = held.splines.get(spline_marker).expect("the spline is held");
    assert_eq!(
        spline_read.endpoint_refs,
        ["synthetic:test:id#point-0", "synthetic:test:id#point-2"]
    );
    for (end, expected) in ends.iter().zip([[0.0, 0.0], [20.0, 0.0]]) {
        assert!((end.u - expected[0]).hypot(end.v - expected[1]) <= 1.0e-9);
    }
    let held_spline = spline_read.record.geometry.clone();
    let line = entities
        .iter_mut()
        .find(|entity| entity.native_ref.as_deref() == Some(spline_marker))
        .unwrap();
    line.geometry = line_geometry([0.0, 0.0], [20.0, 0.0]);
    let id = line.id().clone();
    let mut losses = Vec::new();
    finalize_unread_marker_entities(&mut entities, held, &mut losses);
    let replaced = entities.iter().find(|entity| *entity.id() == id).unwrap();
    assert_eq!(replaced.geometry, held_spline);
    assert!(losses
        .iter()
        .all(|loss| loss.code != SldprtLossCode::SketchArcRecordConflict.kind()));
}

/// Three point records, then a quadratic spline record through them (fit
/// points 0, 1 and 2, control points (0, 0), (0.01, 0.02) and (0.02, 0) m,
/// knots 0, 0, 0, 1, 1, 1) in the form `docs/formats/sldprt.md` §2.3 states;
/// the offsets of the point records and of the spline record.
fn framed_spline_sketch() -> (Vec<u8>, [usize; 3], usize) {
    let mut payload = vec![0; 7];
    payload.extend_from_slice(&3u32.to_le_bytes());
    payload.extend_from_slice(&[0; 6]);
    payload.extend_from_slice(&1u32.to_le_bytes());
    let mut points = [0; 3];
    for (at, [u, v]) in points
        .iter_mut()
        .zip([[0.0f64, 0.0f64], [0.01, 0.01], [0.02, 0.0]])
    {
        *at = payload.len();
        sketch_record_head(&mut payload);
        payload.extend_from_slice(&0x1eu16.to_le_bytes());
        payload.extend_from_slice(&u.to_le_bytes());
        payload.extend_from_slice(&v.to_le_bytes());
        payload.extend_from_slice(&[0; 10]);
        payload.extend_from_slice(&(-2i32).to_le_bytes());
        payload.extend_from_slice(&[0; 46]);
    }
    payload.extend_from_slice(&0u32.to_le_bytes());
    let spline = payload.len();
    sketch_record_head(&mut payload);
    payload[spline + 29..spline + 31].copy_from_slice(&1u16.to_le_bytes());
    payload.extend_from_slice(&0u16.to_le_bytes());
    payload.extend_from_slice(&2u16.to_le_bytes());
    payload.extend_from_slice(&1u32.to_le_bytes());
    payload.extend_from_slice(&(-1.0f64).to_le_bytes());
    payload.extend_from_slice(&2i32.to_le_bytes());
    payload.extend_from_slice(&3u16.to_le_bytes());
    let name = b"cptsSplineList_c";
    payload.extend_from_slice(&[0xff, 0xff]);
    payload.extend_from_slice(&1u16.to_le_bytes());
    payload.extend_from_slice(&u16::try_from(name.len()).unwrap().to_le_bytes());
    payload.extend_from_slice(name);
    payload.extend_from_slice(&3u16.to_le_bytes());
    for index in 0u16..3 {
        payload.extend_from_slice(&0x8305u16.to_le_bytes());
        payload.extend_from_slice(&index.to_le_bytes());
        payload.extend_from_slice(&(-1i32).to_le_bytes());
        payload.extend_from_slice(&0u32.to_le_bytes());
    }
    payload.extend_from_slice(&[0; 8]);
    payload.extend_from_slice(&(-1000.0f64).to_le_bytes());
    payload.extend_from_slice(&(-1000.0f64).to_le_bytes());
    payload.extend_from_slice(&[0; 8]);
    payload.extend_from_slice(&9u32.to_le_bytes());
    payload.extend_from_slice(&[0; 50]);
    let knots = [0.0f64, 0.0, 0.0, 1.0, 1.0, 1.0];
    payload.extend_from_slice(&u32::try_from(knots.len()).unwrap().to_le_bytes());
    for knot in knots {
        payload.extend_from_slice(&knot.to_le_bytes());
    }
    let poles = [[0.0f64, 0.0, 0.0], [0.01, 0.02, 0.0], [0.02, 0.0, 0.0]];
    payload.extend_from_slice(&u32::try_from(poles.len()).unwrap().to_le_bytes());
    for coordinate in poles.into_iter().flatten() {
        payload.extend_from_slice(&coordinate.to_le_bytes());
    }
    payload.extend_from_slice(&0u32.to_le_bytes());
    payload.extend_from_slice(&[0; 10]);
    (payload, points, spline)
}

/// `docs/formats/sldprt.md` §2: every curve record of a framed `sgSketch`
/// object that a feature object holds is read, also where no marker stands
/// on it. A feature object whose only marker gives no entity keeps the
/// spline its record reads, and charges no unread curve record.
#[test]
fn a_sketch_without_entity_markers_keeps_the_curve_its_record_reads() {
    let (payload, _, spline) = framed_spline_sketch();
    let relation = marker_at(
        "relation",
        0,
        0,
        SketchInputKind::Relation(SketchRelationKind::Vertical),
        None,
    );
    let mut losses = Vec::new();
    let (sketches, entities, _) = charged_projection(vec![relation], payload, &mut losses);
    assert_eq!(sketches.len(), 1);
    let [curve] = entities.as_slice() else {
        panic!("the sketch holds {entities:?}");
    };
    assert!(curve.id().as_str().ends_with(&format!(":record:{spline}")));
    let SketchGeometryDefinition::Nurbs { curve } = curve.geometry.definition() else {
        panic!(
            "the spline record reads as {:?}",
            curve.geometry.definition()
        );
    };
    assert_eq!(curve.degree(), 2);
    assert!(losses
        .iter()
        .all(|loss| loss.code != SldprtLossCode::SketchCurveRecordUnread.kind()));
}

/// The guard of a feature object whose markers give no entity: where the
/// feature's markers stand in another lane, the lane without them binds the
/// feature to no sketch of records alone, and the lane with them reads its
/// markers.
#[test]
fn a_lane_without_the_features_markers_binds_no_sketch_of_records() {
    let (spline_payload, _, _) = framed_spline_sketch();
    let mut records_lane = test_lane("lane-a", Vec::new(), spline_payload);
    records_lane.names = vec![crate::records::FeatureInputName {
        id: "name".into(),
        parent: "lane-a".into(),
        ordinal: 0,
        offset: 0,
        object_id: None,
        value: "generated-profile".into(),
    }];
    let points = [[0.0, 0.0], [0.01, 0.0]];
    let (payload, point_offsets, line_offsets) = framed_line_sketch(&points, &[(0, 1, 4)]);
    let mut markers = point_offsets
        .iter()
        .zip(points)
        .enumerate()
        .map(|(index, (&offset, coordinates))| {
            marker_at(
                &format!("synthetic:test:id#point-{index}"),
                u32::try_from(index).unwrap(),
                offset,
                SketchInputKind::Point,
                Some(coordinates),
            )
        })
        .collect::<Vec<_>>();
    markers.push(marker_at(
        "synthetic:test:id#line",
        2,
        line_offsets[0],
        SketchInputKind::LineOrCircle,
        None,
    ));
    let marker_lane = test_lane("lane-b", markers, payload);
    let (sketches, entities, _) = lanes_projection(&[records_lane, marker_lane], &mut Vec::new());
    assert!(
        sketches
            .iter()
            .all(|sketch| !sketch.id.as_str().contains("lane-a")),
        "{sketches:?}"
    );
    assert!(entities.iter().any(|entity| {
        entity.native_ref.as_deref() == Some("synthetic:test:id#line")
            && matches!(
                entity.geometry.definition(),
                SketchGeometryDefinition::Line { .. }
            )
    }));
}

/// A relation marker in the lane without the feature's geometry markers does
/// not bind a sketch of records. The geometry markers in the other lane do.
#[test]
fn a_relation_marker_does_not_bind_a_sketch_of_records_beside_geometry() {
    let (spline_payload, _, _) = framed_spline_sketch();
    let relation = marker_at(
        "relation",
        0,
        0,
        SketchInputKind::Relation(SketchRelationKind::Vertical),
        None,
    );
    let mut records_lane = test_lane("lane-a", vec![relation], spline_payload);
    records_lane.names = vec![crate::records::FeatureInputName {
        id: "name".into(),
        parent: "lane-a".into(),
        ordinal: 0,
        offset: 0,
        object_id: None,
        value: "generated-profile".into(),
    }];
    let points = [[0.0, 0.0], [0.01, 0.0]];
    let (payload, point_offsets, line_offsets) = framed_line_sketch(&points, &[(0, 1, 4)]);
    let mut markers = point_offsets
        .iter()
        .zip(points)
        .enumerate()
        .map(|(index, (&offset, coordinates))| {
            marker_at(
                &format!("synthetic:test:id#point-{index}"),
                u32::try_from(index).unwrap(),
                offset,
                SketchInputKind::Point,
                Some(coordinates),
            )
        })
        .collect::<Vec<_>>();
    markers.push(marker_at(
        "synthetic:test:id#line",
        2,
        line_offsets[0],
        SketchInputKind::LineOrCircle,
        None,
    ));
    let marker_lane = test_lane("lane-b", markers, payload);
    let (sketches, entities, _) = lanes_projection(&[records_lane, marker_lane], &mut Vec::new());
    assert!(
        sketches
            .iter()
            .all(|sketch| !sketch.id.as_str().contains("lane-a")),
        "{sketches:?}"
    );
    assert!(entities.iter().any(|entity| {
        entity.native_ref.as_deref() == Some("synthetic:test:id#line")
            && matches!(
                entity.geometry.definition(),
                SketchGeometryDefinition::Line { .. }
            )
    }));
}
