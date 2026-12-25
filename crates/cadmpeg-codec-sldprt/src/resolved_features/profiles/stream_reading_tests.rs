// SPDX-License-Identifier: Apache-2.0

use crate::test_support::records::feature_node;
use std::collections::BTreeMap;

use crate::design_read::nodes::{Node, Profile, Role};
use crate::design_read::sketches::{
    Sketch, SketchEntity, SketchEntityUse, SketchGeometry, SketchGeometryDefinition,
    SketchPlacement, SketchProfiles,
};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::Length;

use super::{
    finalize_unread_marker_entities, project_marker_backed_sketches, HeldMarkerGeometry,
    MarkerSketchEntities, MarkerSources,
};
use crate::loss::SldprtLossCode;
use crate::records::{
    Feature as NativeFeature, FeatureHistory, FeatureInputLane, FeatureSource, SketchInputEntity,
    SketchInputKind,
};
use crate::resolved_features::stream_readings::tests::solid;
use crate::resolved_features::stream_readings::SolidEdges;
use crate::test_support::sketch_records::framed_line_sketch;

const LANE: &str = "lane";
const NAME: &str = "generated-profile";
/// The sides of the box the marker records draw, in millimetres.
const BOX: [f64; 2] = [460.0, 60.0];

fn marker_sketch_id() -> SketchId {
    SketchId::mint(format!("sldprt:model:sketch#markers:{LANE}:1")).unwrap()
}

fn stream_id(stream: usize) -> SketchId {
    SketchId::mint(format!("sldprt:model:sketch#7:{stream}:0")).unwrap()
}

fn sketch_feature_id() -> FeatureId {
    FeatureId::mint("synthetic:test:id#feature").unwrap()
}

/// The point and curve markers of a framed `sgSketch` object that draws the
/// box `BOX`.
fn box_markers() -> (Vec<SketchInputEntity>, Vec<u8>) {
    box_markers_in(LANE)
}

/// `box_markers` of the lane `lane`, with marker ids prefixed by the lane
/// where it is not `LANE`.
fn box_markers_in(lane: &str) -> (Vec<SketchInputEntity>, Vec<u8>) {
    box_markers_with(lane, &[], &[])
}

/// `box_markers_in` with point records and point markers at `points`
/// (metres) after the corners, and curve records `curves` after the edges
/// with no marker on them.
fn box_markers_with(
    lane: &str,
    points: &[[f64; 2]],
    curves: &[(u16, u16, u16)],
) -> (Vec<SketchInputEntity>, Vec<u8>) {
    let corners = [
        [0.0, 0.0],
        [BOX[0] / 1000.0, BOX[1] / 1000.0],
        [0.0, BOX[1] / 1000.0],
        [BOX[0] / 1000.0, 0.0],
    ]
    .into_iter()
    .chain(points.iter().copied())
    .collect::<Vec<_>>();
    let edges = [(0, 3, 4), (0, 2, 4), (2, 1, 4), (3, 1, 4)]
        .into_iter()
        .chain(curves.iter().copied())
        .collect::<Vec<_>>();
    let (payload, points, mut lines) = framed_line_sketch(&corners, &edges);
    lines.truncate(4);
    let prefix = if lane == LANE {
        String::new()
    } else {
        format!("{lane}:")
    };
    let marker =
        |id: String, ordinal: usize, offset: u64, kind, coordinates_m: Option<[f64; 2]>| {
            let mut marker = SketchInputEntity::new(
                format!("{prefix}{id}"),
                lane,
                u32::try_from(ordinal).unwrap(),
                offset,
                kind,
            );
            marker.feature_ref = Some("feature-native".into());
            marker.coordinates_m = coordinates_m.and_then(cadmpeg_ir::units::FiniteVector::new);
            marker
        };
    let mut markers = Vec::new();
    for (index, (offset, coordinates)) in points.iter().zip(corners.iter().copied()).enumerate() {
        markers.push(marker(
            format!("corner{index}"),
            index,
            *offset,
            SketchInputKind::Point,
            Some(coordinates),
        ));
    }
    for (index, offset) in lines.iter().enumerate() {
        markers.push(marker(
            format!("edge{index}"),
            points.len() + index,
            *offset,
            SketchInputKind::LineOrCircle,
            None,
        ));
    }
    (markers, payload)
}

fn entity(sketch: &SketchId, name: &str, geometry: SketchGeometryDefinition) -> SketchEntity {
    SketchEntity::new(
        SketchEntityId::mint(format!(
            "synthetic:test:id#{}-{name}",
            sketch.as_str().rsplit_once('#').map_or("", |(_, key)| key)
        ))
        .unwrap(),
        sketch.clone(),
        SketchGeometry::try_from(geometry).unwrap(),
    )
}

fn circle(sketch: &SketchId, name: &str, radius: f64) -> SketchEntity {
    entity(
        sketch,
        name,
        SketchGeometryDefinition::Circle {
            center: Point2::new(0.0, 0.0),
            radius: Length::new(radius).unwrap(),
        },
    )
}

fn rectangle(sketch: &SketchId) -> Vec<SketchEntity> {
    let [width, height] = BOX;
    let corners = [
        Point2::new(0.0, 0.0),
        Point2::new(width, 0.0),
        Point2::new(width, height),
        Point2::new(0.0, height),
    ];
    (0..4)
        .map(|index| {
            entity(
                sketch,
                &format!("side{index}"),
                SketchGeometryDefinition::Line {
                    start: corners[index],
                    end: corners[(index + 1) % 4],
                },
            )
        })
        .collect()
}

/// A profile-stream sketch of `entities`, one loop per group.
fn stream_sketch(
    id: &SketchId,
    name: Option<&str>,
    loops: &[&[SketchEntity]],
) -> (Sketch, Vec<SketchEntity>) {
    let profiles = loops
        .iter()
        .map(|entities| {
            entities
                .iter()
                .map(|entity| SketchEntityUse {
                    entity: entity.id().clone(),
                    reversed: false,
                })
                .collect()
        })
        .collect::<Vec<_>>();
    let sketch = Sketch {
        id: id.clone(),
        name: name.map(str::to_owned),
        configuration: None,
        placement: SketchPlacement::try_resolved(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
        profiles: SketchProfiles::try_from(profiles).unwrap(),
        native_ref: Some(LANE.into()),
    };
    (
        sketch,
        loops
            .iter()
            .flat_map(|entities| entities.iter().cloned())
            .collect(),
    )
}

fn feature(id: FeatureId, native: &str, name: &str, role: Role) -> Node {
    feature_node(id, Some(name), native, role)
}

struct Decoded {
    features: Vec<Node>,
    sketches: Vec<Sketch>,
    entities: Vec<SketchEntity>,
    losses: Vec<LossNote>,
    /// The sketch a second marker pass binds the sketch feature to, from
    /// the feature's first binding and the first pass's sketches, as the
    /// pass over configuration states does.
    rebound: Option<SketchId>,
}

/// Runs the marker pass, the finalize pass and the consumer binding over one
/// sketch feature bound to the profile-stream sketch `bound`, whose marker
/// records draw the box, and one revolve that consumes the sketch feature.
fn decode(streams: Vec<(Sketch, Vec<SketchEntity>)>, bound: &SketchId) -> Decoded {
    decode_markers(streams, bound, box_markers(), true)
}

/// `decode` with the marker records `markers` in place of the box's, and a
/// revolve that consumes the sketch feature only where `revolve` holds.
fn decode_markers(
    streams: Vec<(Sketch, Vec<SketchEntity>)>,
    bound: &SketchId,
    markers: (Vec<SketchInputEntity>, Vec<u8>),
    revolve: bool,
) -> Decoded {
    decode_on(streams, bound, markers, revolve, &SolidEdges::default())
}

/// `decode_markers` with a decoded solid whose edges are `solid`.
fn decode_on(
    streams: Vec<(Sketch, Vec<SketchEntity>)>,
    bound: &SketchId,
    markers: (Vec<SketchInputEntity>, Vec<u8>),
    revolve: bool,
    solid: &SolidEdges,
) -> Decoded {
    decode_lanes(streams, bound, vec![(LANE, None, markers)], revolve, solid)
}

type LaneInput<'a> = (&'a str, Option<&'a str>, (Vec<SketchInputEntity>, Vec<u8>));

/// `decode_on` over one lane per entry of `lanes`, each with its id, its
/// configuration and its marker records.
fn decode_lanes(
    streams: Vec<(Sketch, Vec<SketchEntity>)>,
    bound: &SketchId,
    lanes: Vec<LaneInput<'_>>,
    revolve: bool,
    solid: &SolidEdges,
) -> Decoded {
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
            name: NAME.into(),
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
    let mut features = vec![feature(
        sketch_feature_id(),
        "feature-native",
        NAME,
        Role::Sketch(Some(bound.clone())),
    )];
    if revolve {
        features.push(feature(
            FeatureId::mint("synthetic:test:id#revolve").unwrap(),
            "revolve-native",
            "revolve",
            Role::Revolve(Profile::Record("feature-native".into())),
        ));
    }
    let lanes = lanes
        .into_iter()
        .map(|(id, configuration, (markers, payload))| FeatureInputLane {
            id: id.into(),
            configuration: configuration.map(str::to_owned),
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
        })
        .collect::<Vec<_>>();
    let (mut sketches, entities): (Vec<_>, Vec<Vec<_>>) = streams.into_iter().unzip();
    let mut entities = entities.into_iter().flatten().collect::<Vec<_>>();
    let mut held = HeldMarkerGeometry::default();
    let initial = features.clone();
    let mut losses = Vec::new();
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &arena,
        &cadmpeg_core::decode::DecodePolicy::service(),
    )
    .unwrap();
    project_marker_backed_sketches(
        &ctx,
        &mut features,
        &mut sketches,
        MarkerSketchEntities {
            projected: &mut entities,
            held: &mut held,
            texts: &mut Vec::new(),
        },
        MarkerSources {
            histories: &histories,
            lanes: &lanes,
            solid,
        },
        &mut losses,
    )
    .unwrap();
    let unbound =
        finalize_unread_marker_entities(&mut entities, held, &mut losses).unbound_readings;
    let mut again = initial;
    let mut finalized = HeldMarkerGeometry::after_finalized(&entities);
    project_marker_backed_sketches(
        &ctx,
        &mut again,
        &mut sketches,
        MarkerSketchEntities {
            projected: &mut entities,
            held: &mut finalized,
            texts: &mut Vec::new(),
        },
        MarkerSources {
            histories: &histories,
            lanes: &lanes,
            solid,
        },
        &mut losses,
    )
    .unwrap();
    let rebound = bound_sketch(&again).cloned();
    let read = crate::design_read::DesignRead {
        nodes: features.clone(),
        sketches,
        sketch_entities: entities,
        ..Default::default()
    };
    crate::resolved_features::stream_readings::note_stream_readings(&read, &unbound, &mut losses);
    Decoded {
        features,
        sketches: read.sketches,
        entities: read.sketch_entities,
        losses,
        rebound,
    }
}

fn bound_sketch(features: &[Node]) -> Option<&SketchId> {
    features[0].sketch()
}

fn second_readings(losses: &[LossNote]) -> Vec<&str> {
    notes(losses, SldprtLossCode::SketchSecondReading)
}

fn notes(losses: &[LossNote], code: SldprtLossCode) -> Vec<&str> {
    cadmpeg_test_support::losses::charged_kind(losses, &code.kind())
}

/// The radius-signature step left the feature's own interval-bound stream
/// sketch, the box, unbound with the feature's name and bound the feature to
/// another feature's stream circle. The feature binds the box its marker
/// records draw; the unbound box is named a second reading of it, and the
/// circle is no reading of it.
#[test]
fn the_stream_box_a_signature_binding_left_unbound_is_a_second_reading() {
    let circle_id = stream_id(0);
    let box_id = stream_id(1);
    let circle = circle(&circle_id, "circle", 12.0);
    let sides = rectangle(&box_id);
    let decoded = decode(
        vec![
            stream_sketch(&circle_id, Some(NAME), &[&[circle]]),
            stream_sketch(&box_id, Some(NAME), &[&sides]),
        ],
        &circle_id,
    );
    assert_eq!(bound_sketch(&decoded.features), Some(&marker_sketch_id()));
    let readings = second_readings(&decoded.losses);
    assert_eq!(readings.len(), 1, "{readings:?}");
    assert!(readings[0].starts_with(&format!("sketch {box_id}:")));
    assert!(readings[0].contains(marker_sketch_id().as_str()));
    assert!(decoded.sketches.iter().any(|sketch| sketch.id == box_id));
    assert!(decoded.sketches.iter().any(|sketch| sketch.id == circle_id));
}

/// A stream circle whose loop has the length of the marker box's loop keeps
/// the binding (`sldprt.md`, marker records against a profile-stream
/// sketch), but its geometry is not the box's: the marker box joins the
/// model unbound, and its loss states that it adds loops.
#[test]
fn a_stream_circle_with_the_marker_loop_length_keeps_the_marker_box_unbound() {
    let circle_id = stream_id(0);
    let [width, height] = BOX;
    let radius = 2.0 * (width + height) / std::f64::consts::TAU;
    let decoded = decode(
        vec![stream_sketch(
            &circle_id,
            Some(NAME),
            &[&[circle(&circle_id, "circle", radius)]],
        )],
        &circle_id,
    );
    assert_eq!(bound_sketch(&decoded.features), Some(&circle_id));
    assert_eq!(decoded.rebound.as_ref(), Some(&circle_id));
    assert_marker_box_retained(&decoded);
    assert!(unbound_note(&decoded).contains("closes loops that the stream sketch does not"));
}

fn assert_no_marker_sketch(decoded: &Decoded) {
    assert!(decoded
        .sketches
        .iter()
        .all(|sketch| sketch.id != marker_sketch_id()));
    assert!(decoded
        .entities
        .iter()
        .all(|entity| entity.sketch != marker_sketch_id()));
}

/// The one `sketch.marker-reading-unbound` note of `decoded`.
fn unbound_note(decoded: &Decoded) -> &str {
    let unbound = notes(&decoded.losses, SldprtLossCode::SketchMarkerReadingUnbound);
    let [note] = unbound.as_slice() else {
        panic!("one unbound reading: {unbound:?}");
    };
    note
}

fn assert_marker_box_retained(decoded: &Decoded) {
    let entities = decoded
        .entities
        .iter()
        .filter(|entity| entity.sketch == marker_sketch_id())
        .collect::<Vec<_>>();
    assert_eq!(entities.len(), 8);
    assert!(entities.iter().all(|entity| entity.native_ref.is_some()));
    assert_eq!(
        entities
            .iter()
            .filter(|entity| matches!(
                entity.geometry.definition(),
                SketchGeometryDefinition::Point { .. }
            ))
            .count(),
        4
    );
    assert_eq!(
        entities
            .iter()
            .filter(|entity| matches!(
                entity.geometry.definition(),
                SketchGeometryDefinition::Line { .. }
            ))
            .count(),
        4
    );
}

/// A held arc handle whose inline points define no minor arc keeps its
/// marker role after the finalize pass, so the marker sketch that holds it
/// does not take the binding from a stream circle either.
#[test]
fn a_marker_sketch_with_a_held_arc_handle_leaves_the_stream_circle_bound() {
    let circle_id = stream_id(0);
    let circle = circle(&circle_id, "circle", 40.0);
    let (mut markers, mut payload) = box_markers();
    let at = u64::try_from(payload.len()).unwrap();
    payload.extend(super::unread_marker_tests::inline_arc_record(
        [0.0, 0.0],
        [0.001, 0.0],
        [0.001, 1.0e-15],
    ));
    let mut arc = SketchInputEntity::new("arc", LANE, 99, at, SketchInputKind::Arc);
    arc.feature_ref = Some("feature-native".into());
    arc.coordinates_m = cadmpeg_ir::units::FiniteVector::new([0.0, 0.0]);
    markers.push(arc);
    let decoded = decode_markers(
        vec![stream_sketch(&circle_id, Some(NAME), &[&[circle]])],
        &circle_id,
        (markers, payload),
        true,
    );
    assert_eq!(bound_sketch(&decoded.features), Some(&circle_id));
    assert!(decoded
        .sketches
        .iter()
        .all(|sketch| sketch.id != marker_sketch_id()));
    assert!(
        decoded
            .losses
            .iter()
            .all(|loss| loss.code != SldprtLossCode::SketchHandleUnresolved.kind()),
        "the held handle leaves with the marker sketch"
    );
}

/// The marker sketch of one feature that two lanes read alike joins the
/// model once, with one loss.
#[test]
fn a_marker_sketch_two_lanes_read_alike_is_retained_once() {
    let stream = stream_id(0);
    let mut stream_read = stream_sketch(&stream, Some(NAME), &[&[circle(&stream, "circle", 5.0)]]);
    stream_read.0.placement = SketchPlacement::Unresolved {};
    let decoded = decode_lanes(
        vec![stream_read],
        &stream,
        vec![
            (LANE, None, box_markers()),
            ("lane-b", None, box_markers_in("lane-b")),
        ],
        false,
        &SolidEdges::default(),
    );
    assert_eq!(bound_sketch(&decoded.features), Some(&stream));
    assert_eq!(decoded.rebound.as_ref(), Some(&stream));
    let marker_sketches = decoded
        .sketches
        .iter()
        .filter(|sketch| {
            sketch
                .id
                .as_str()
                .starts_with("sldprt:model:sketch#markers:")
        })
        .collect::<Vec<_>>();
    assert_eq!(marker_sketches.len(), 1, "{marker_sketches:?}");
    unbound_note(&decoded);
}

/// A marker sketch that adds an open curve to the stream sketch but has an
/// entity without planar geometry is not read, and a loss names it, the
/// stream sketch, and its open curve.
#[test]
fn a_non_planar_marker_sketch_with_an_open_curve_is_a_dropped_reading() {
    let stream = stream_id(0);
    let sides = rectangle(&stream);
    let (mut markers, mut payload) = box_markers();
    let stray = u64::try_from(payload.len()).unwrap();
    payload.extend([0; 16]);
    let mut handle =
        SketchInputEntity::new("stray", LANE, 99, stray, SketchInputKind::LineOrCircle);
    handle.feature_ref = Some("feature-native".into());
    markers.push(handle);
    let decoded = decode_markers(
        vec![stream_sketch(&stream, Some(NAME), &[&sides])],
        &stream,
        (markers, payload),
        true,
    );
    assert_eq!(bound_sketch(&decoded.features), Some(&stream));
    assert_eq!(decoded.rebound.as_ref(), Some(&stream));
    assert_no_marker_sketch(&decoded);
    let dropped = notes(&decoded.losses, SldprtLossCode::SketchMarkerReadingDropped);
    let [note] = dropped.as_slice() else {
        panic!("one dropped reading: {dropped:?}");
    };
    assert!(note.starts_with(&format!("sketch {}:", marker_sketch_id())));
    assert!(note.contains(stream.as_str()));
    assert!(note.contains("draws curves that close no loop"));
    assert!(notes(&decoded.losses, SldprtLossCode::SketchMarkerReadingUnbound).is_empty());
}

/// A pass that meets the marker sketch already read, as the pass over
/// configuration states does, with the marker sketch parallel to the stream
/// circle below it: where the decoded solid carries the circle on its edges
/// and not the marker sketch's box on the circle's plane, the feature keeps
/// the circle. Where the solid also carries the box there, or carries
/// nothing, the feature binds the marker sketch.
#[test]
fn a_read_marker_sketch_off_the_solid_leaves_a_stream_circle_on_it_bound() {
    let circle_id = stream_id(0);
    let marker_id = marker_sketch_id();
    let streams = || {
        let circle = circle(&circle_id, "circle", 40.0);
        let mut marker = stream_sketch(&marker_id, Some(NAME), &[&rectangle(&marker_id)]);
        marker.0.placement = SketchPlacement::try_resolved(
            Point3::new(0.0, 0.0, -30.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap();
        vec![stream_sketch(&circle_id, Some(NAME), &[&[circle]]), marker]
    };
    let [width, height] = BOX;
    let corners = [
        [0.0, 0.0, 0.0],
        [width, 0.0, 0.0],
        [width, height, 0.0],
        [0.0, height, 0.0],
    ];
    let box_on_circle_plane = (0..4)
        .map(|index| (corners[index], corners[(index + 1) % 4]))
        .collect::<Vec<_>>();
    let rim = ([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], 40.0);
    let bound_on = |solid: &SolidEdges| {
        let decoded = decode_on(streams(), &circle_id, box_markers(), false, solid);
        (bound_sketch(&decoded.features).cloned(), decoded.rebound)
    };
    let kept = Some(circle_id.clone());
    let switched = Some(marker_id.clone());
    assert_eq!(bound_on(&solid(&[], &[rim])), (kept.clone(), kept));
    assert_eq!(
        bound_on(&solid(&box_on_circle_plane, &[rim])),
        (switched.clone(), switched.clone())
    );
    assert_eq!(
        bound_on(&SolidEdges::default()),
        (switched.clone(), switched)
    );
}

/// The marker sketches of `decoded`, from any lane.
fn marker_sketches(decoded: &Decoded) -> Vec<&Sketch> {
    decoded
        .sketches
        .iter()
        .filter(|sketch| {
            sketch
                .id
                .as_str()
                .starts_with("sldprt:model:sketch#markers:")
        })
        .collect()
}

/// Equal geometry in two configurations retains one sketch per configuration.
#[test]
fn a_marker_sketch_two_configurations_read_alike_keeps_both() {
    let stream = stream_id(0);
    let mut stream_read = stream_sketch(&stream, Some(NAME), &[&[circle(&stream, "circle", 5.0)]]);
    stream_read.0.placement = SketchPlacement::Unresolved {};
    let decoded = decode_lanes(
        vec![stream_read],
        &stream,
        vec![
            (LANE, Some("A"), box_markers()),
            ("lane-b", Some("B"), box_markers_in("lane-b")),
        ],
        false,
        &SolidEdges::default(),
    );
    let kept = marker_sketches(&decoded);
    assert_eq!(kept.len(), 2);
    assert_eq!(kept[0].configuration.as_deref(), Some("A"));
    assert_eq!(kept[1].configuration.as_deref(), Some("B"));
    assert_eq!(
        notes(&decoded.losses, SldprtLossCode::SketchMarkerReadingUnbound).len(),
        2
    );
    assert!(notes(&decoded.losses, SldprtLossCode::SketchMarkerReadingDropped).is_empty());
}
