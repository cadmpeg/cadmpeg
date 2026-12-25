// SPDX-License-Identifier: Apache-2.0

use crate::test_support::history::bare_lane;
use crate::test_support::sketch_records::unstated_marker;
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
        native_payload: payload.into(),
        sketch_entities: markers,
        ..bare_lane(id)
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
    let mut payload = marker_payload(prefix, 138 + prefix.len());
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
