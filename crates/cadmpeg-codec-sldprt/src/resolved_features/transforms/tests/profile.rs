//! Marker-backed profile sketch and owned-edge tests.

use super::marker;
use crate::design_read::nodes::{Node, Plane, Role};
use crate::design_read::parameters::{DimensionDisplay, Parameter, ParameterValue};
use crate::design_read::relations::SketchLocus;
use crate::design_read::sketches::{
    Sketch, SketchEntity, SketchEntityUse, SketchGeometry, SketchGeometryDefinition,
    SketchPlacement,
};
use crate::records::operand_tag::NativeOperandTag;
use crate::records::FeatureSource;
use crate::records::ObjectId;
use crate::records::{
    Feature as NativeFeature, FeatureHistory, FeatureInputEdgeSelection, FeatureInputLane,
    FeatureInputName, FeatureInputOperand, FeatureInputOperandKind, FeatureInputRelationFamily,
    FeatureInputRelationInstance, SketchInputKind, SketchInputLink, SketchRelationKind,
};
use crate::resolved_features::component_paths::project_dissected_sketches;
use crate::resolved_features::curves::closed_marker_profiles;
use crate::resolved_features::curves::fitted_marker_circle;
use crate::resolved_features::curves::resolve_connected_marker_arcs;
use crate::resolved_features::dimensions::project_marker_dimensioned_circles;
use crate::resolved_features::profiles::{
    project_marker_backed_sketches, HeldMarkerGeometry, MarkerSketchEntities,
};
use crate::resolved_features::relation_loci::doubled_profile_distance_loci;
use crate::resolved_features::relation_loci::relation_operand_marker;
use crate::resolved_features::selections::input_owned_edge_selections;
use crate::resolved_features::LEGACY_EXTENDED_SKETCH_MARKER;
use crate::resolved_features::LEGACY_SKETCH_MARKER;
use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::Length;
use std::collections::{BTreeMap, HashMap};

const EPS_FIT: f64 = 1.0e-8;
const EPS_ARC_CONNECT: f64 = 1.0e-8;

#[test]
fn a_sketch_without_a_plane_record_after_a_plane_object_lies_on_that_plane() {
    const LANE: &str = "sldprt:feature-input:resolved-features#1";
    let native_feature = |id: &str, source: u32, name: &str, xml_tag: &str| NativeFeature {
        id: id.into(),
        parent: "history".into(),
        xml_tag: xml_tag.into(),
        tree_parent: None,
        source_id: FeatureSource::from_value(source),
        ordinal: source,
        name: name.into(),
        kind: String::new(),
        input_class: None,
        suppressed: false,
        parameters: BTreeMap::new(),
        dimension_properties: BTreeMap::new(),
        properties: BTreeMap::new(),
        text: None,
        content: Vec::new(),
    };
    let histories = vec![FeatureHistory {
        id: "history".into(),
        part_name: None,
        properties: BTreeMap::new(),
        content: Vec::new(),
        configurations: Vec::new(),
        features: vec![
            native_feature("front-native", 2, "Front Plane", "Feature"),
            native_feature("plane-native", 5, "Plane1", "Feature"),
            native_feature("sketch-native", 7, "Sketch1", "Sketch"),
        ],
    }];
    let node = |id: &str, native_ref: &str, role| Node {
        id: FeatureId::mint(id).expect("identity grammar"),
        name: None,
        suppressed: false,
        native_ref: native_ref.into(),
        role,
        references: Vec::new(),
        repeats: None,
    };
    let lifted = cadmpeg_ir::units::OrthogonalPlaneFrame::new(
        Point3::new(0.0, 0.0, 24.6),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
    )
    .unwrap();
    let mut features = vec![
        node(
            "synthetic:test:id#front",
            "front-native",
            Role::Plane(Plane::Principal(
                crate::classification::PrincipalPlane::Front,
            )),
        ),
        node(
            "synthetic:test:id#plane",
            "plane-native",
            Role::Plane(Plane::Placed {
                frame: lifted,
                constructed: false,
            }),
        ),
        node(
            "synthetic:test:id#sketch",
            "sketch-native",
            Role::Sketch(None),
        ),
    ];
    // The plane object holds the Front reference that it is parallel to.
    let mut payload = vec![0; 100];
    payload.extend_from_slice(b"moCompRefPlane_c");
    payload.extend([0; 12]);
    payload.extend(2u32.to_le_bytes());
    payload.extend(0x6554_f1b8_u32.to_le_bytes());
    payload.extend([0, 0, 3, 0]);
    payload.extend([0; 27]);
    payload.extend(1.0f64.to_le_bytes());
    payload.extend([
        0x00, 0x00, 0x00, 0x04, 0x00, 0x00, 0x00, 0xf9, 0xff, 0xff, 0xff, 0x00, 0x00, 0x00, 0x00,
        0x65,
    ]);
    payload.resize(600, 0);
    let name = |ordinal, offset, value: &str, object| FeatureInputName {
        id: format!("name-{ordinal}"),
        parent: LANE.into(),
        ordinal,
        offset,
        value: value.into(),
        object_id: ObjectId::from_value(object),
    };
    let lane_marker = |id: &str, ordinal, offset, coordinates_m: [f64; 2]| {
        let mut marker = crate::records::SketchInputEntity::new(
            String::from(id),
            String::from(LANE),
            ordinal,
            offset,
            SketchInputKind::Point,
        );
        marker.feature_ref = Some("sketch-native".into());
        marker.coordinates_m = cadmpeg_ir::units::FiniteVector::new(coordinates_m);
        marker
    };
    let side = |id: &str, ordinal, offset, first: &str, second: &str| {
        let mut line = lane_marker(id, ordinal, offset, [0.0, 0.0]);
        line.reclassify(SketchInputKind::LineOrCircle);
        line.links = crate::records::SketchInputLinks::new(
            0,
            vec![
                SketchInputLink {
                    local_id: 10,
                    entity_ref: first.into(),
                },
                SketchInputLink {
                    local_id: 11,
                    entity_ref: second.into(),
                },
            ],
        );
        line
    };
    let lanes = vec![FeatureInputLane {
        id: LANE.into(),
        configuration: None,
        native_payload: payload.into(),
        classes: Vec::new(),
        names: vec![name(0, 0, "Plane1", 5), name(1, 300, "Sketch1", 7)],
        scalars: Vec::new(),
        relation_bindings: Vec::new(),
        relation_instances: Vec::new(),
        body_selections: Vec::new(),
        edge_selections: Vec::new(),
        surface_selections: Vec::new(),
        generated_surface_identities: Vec::new(),
        references: Vec::new(),
        sketch_entities: vec![
            lane_marker("corner-0", 0, 400, [0.010, 0.011]),
            lane_marker("corner-1", 1, 401, [0.020, 0.010]),
            lane_marker("corner-2", 2, 402, [0.015, 0.020]),
            side("side-0", 3, 403, "corner-0", "corner-1"),
            side("side-1", 4, 404, "corner-1", "corner-2"),
            side("side-2", 5, 405, "corner-2", "corner-0"),
        ],
    }];
    let mut sketches = Vec::new();
    let mut entities = Vec::new();
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &arena,
        &cadmpeg_core::decode::DecodePolicy::service(),
    )
    .expect("marker profile fixture fits service policy");
    let bindings = project_marker_backed_sketches(
        &ctx,
        &mut features,
        &mut sketches,
        MarkerSketchEntities {
            projected: &mut entities,
            held: &mut HeldMarkerGeometry::default(),
            texts: &mut Vec::new(),
        },
        crate::resolved_features::profiles::MarkerSources {
            histories: &histories,
            lanes: &lanes,
            solid: &crate::resolved_features::stream_readings::SolidEdges::default(),
        },
        &mut Vec::new(),
    )
    .expect("marker profile projection fits service policy");

    let [sketch] = sketches.as_slice() else {
        panic!("one sketch: {sketches:?}");
    };
    let (origin, normal, _) = sketch.resolved_placement().expect("the sketch is placed");
    assert_eq!(origin.get(), Point3::new(0.0, 0.0, 24.6));
    assert_eq!(normal.get(), Vector3::new(0.0, 0.0, 1.0));
    assert!(
        bindings.note(&sketches).is_none(),
        "the plane object's read frame is a stored binding, not an assumed one"
    );
}

#[test]
fn doubled_point_distance_constrains_the_owned_profile_line() {
    let mut corner = marker("corner", Some([0.005, 0.005]));
    corner = corner.with_test_identity(Some(4), corner.local_id());
    let mut center = marker("center", Some([0.0025, 0.0025]));
    center = center.with_test_identity(Some(1), center.local_id());
    let mut distance_handle = marker("distance-handle", None);
    distance_handle.reclassify(SketchInputKind::Relation(SketchRelationKind::Distance));
    distance_handle.links = crate::records::SketchInputLinks::new(
        0,
        vec![SketchInputLink {
            local_id: 2,
            entity_ref: center.id().to_string(),
        }],
    );
    let markers = [&corner, &center, &distance_handle]
        .into_iter()
        .map(|marker| (marker.id(), marker))
        .collect::<HashMap<_, _>>();
    let relation = FeatureInputRelationInstance {
        id: "dimension".into(),
        parent: "lane".into(),
        ordinal: 0,
        offset: 0,
        family: FeatureInputRelationFamily::PointPointDistance,
        class_ref: "class".into(),
        feature_ref: "feature-native".into(),
        scalars: crate::records::relation_scalars::RelationScalars::from_refs(
            vec!["sldprt:test:scalar#unselected-1".into()],
            None,
            None,
        )
        .unwrap(),
        operands: ["corner", "center"]
            .into_iter()
            .enumerate()
            .map(|(index, marker)| FeatureInputOperand {
                offset: cadmpeg_core::decode::u64_from_index(index),
                reference_ref: format!("reference-{index}"),
                kind: FeatureInputOperandKind::Native(NativeOperandTag::TAG_BC7C),
                entity_index: u16::try_from(index).expect("test index fits u16"),
                entity_ref: Some(marker.into()),
            })
            .collect(),
    };
    let parameter = Parameter {
        id: ParameterId::mint("synthetic:test:id#width").expect("identity grammar"),
        owner: Some(FeatureId::mint("synthetic:test:id#feature").expect("identity grammar")),
        ordinal: 0,
        name: "width".into(),
        expression: "5".into(),
        display: None,
        value: Some(ParameterValue::Length(Length::new(5.0).unwrap())),
        dependencies: Vec::new(),
        properties: BTreeMap::new(),
        pmi: None,
        native_ref: None,
    };
    let sketch = SketchId::mint("synthetic:test:id#sketch").unwrap();
    let line_id = SketchEntityId::mint("synthetic:test:id#line").unwrap();
    let entities = vec![SketchEntity::new(
        line_id.clone(),
        sketch.clone(),
        SketchGeometry::try_from(SketchGeometryDefinition::Line {
            start: Point2::new(0.0, 0.0),
            end: Point2::new(5.0, 0.0),
        })
        .unwrap(),
    )
    .with_native_ref(Some(corner.id().to_string()))];

    assert_eq!(
        doubled_profile_distance_loci(&relation, (0, 1), &sketch, &parameter, &entities, &markers,),
        Some((
            SketchLocus::Start(line_id.clone()),
            SketchLocus::End(line_id.clone()),
        ))
    );

    let markers_without_handle = [&corner, &center]
        .into_iter()
        .map(|marker| (marker.id(), marker))
        .collect::<HashMap<_, _>>();
    assert_eq!(
        doubled_profile_distance_loci(
            &relation,
            (0, 1),
            &sketch,
            &parameter,
            &entities,
            &markers_without_handle,
        ),
        None
    );
}

#[test]
fn input_owned_edge_vectors_exclude_future_owned_cache_records() {
    let selection = |ordinal, producer: Option<&str>| FeatureInputEdgeSelection {
        id: format!("selection-{ordinal}"),
        parent: "lane".into(),
        ordinal,
        offset: u64::from(ordinal),
        object_name_ref: "name".into(),
        feature_ref: "consumer".into(),
        local_edge_ids: vec![ordinal],
        components: Vec::new(),
        references: Vec::new(),
        producer_feature_refs: producer.into_iter().map(str::to_string).collect(),
        terminal_feature_ref: producer.map(str::to_string),
        mark_reference: false,
    };
    let retained = input_owned_edge_selections(vec![
        selection(0, Some("input")),
        selection(1, None),
        selection(2, Some("input")),
    ]);
    assert_eq!(
        retained
            .iter()
            .map(|selection| selection.ordinal)
            .collect::<Vec<_>>(),
        vec![0, 2]
    );

    let retained = input_owned_edge_selections(vec![selection(3, None), selection(4, None)]);
    assert_eq!(retained.len(), 2);
}

#[test]
fn compact_d6_operand_indexes_point_handles_in_byte_order() {
    let mut first = marker("arc", Some([0.0, 0.0]));
    first = first.with_test_position(first.ordinal(), 10);
    first.reclassify(SketchInputKind::Arc);
    let mut second = marker("point", Some([1.0, 0.0]));
    second = second.with_test_position(second.ordinal(), 20);
    let mut third = marker("line", Some([2.0, 0.0]));
    third = third.with_test_position(third.ordinal(), 30);
    third.reclassify(SketchInputKind::LineOrCircle);
    let mut fourth = marker("constrained-point", Some([3.0, 0.0]));
    fourth = fourth.with_test_position(fourth.ordinal(), 40);
    fourth.reclassify(SketchInputKind::ConstrainedPoint);
    let markers = HashMap::from([
        (first.id(), &first),
        (second.id(), &second),
        (third.id(), &third),
        (fourth.id(), &fourth),
    ]);
    let relation = FeatureInputRelationInstance {
        id: "relation".into(),
        parent: "lane".into(),
        ordinal: 0,
        offset: 0,
        family: FeatureInputRelationFamily::PointPointDistance,
        class_ref: "class".into(),
        feature_ref: "feature-native".into(),
        scalars: crate::records::relation_scalars::RelationScalars::from_refs(
            vec!["sldprt:test:scalar#unselected-2".into()],
            None,
            None,
        )
        .unwrap(),
        operands: vec![FeatureInputOperand {
            offset: 0,
            reference_ref: "reference".into(),
            kind: FeatureInputOperandKind::D6,
            entity_index: 0,
            entity_ref: Some("stored-marker".into()),
        }],
    };

    assert_eq!(
        relation_operand_marker(
            &relation,
            0,
            &SketchId::mint("sldprt:model:sketch#compact:lane:1").unwrap(),
            &markers,
        ),
        Some("point")
    );
    let mut constrained_operand = relation.operands[0].clone();
    constrained_operand.entity_index = 1;
    let constrained_relation = FeatureInputRelationInstance {
        operands: vec![constrained_operand],
        ..relation.clone()
    };
    assert_eq!(
        relation_operand_marker(
            &constrained_relation,
            0,
            &SketchId::mint("sldprt:model:sketch#compact:lane:1").unwrap(),
            &markers,
        ),
        Some("constrained-point")
    );
    assert_eq!(
        relation_operand_marker(
            &relation,
            0,
            &SketchId::mint("synthetic:test:id#sketch").unwrap(),
            &markers
        ),
        Some("stored-marker")
    );
}

#[test]
fn marker_backed_sketch_projects_endpoint_backed_lines_and_minor_arcs() {
    let native_feature = |id: &str, source_id: &str, name: &str| NativeFeature {
        id: id.into(),
        parent: "history".into(),
        xml_tag: "Feature".into(),
        tree_parent: None,
        source_id: Some(FeatureSource::try_from(source_id).expect("test feature source id")),
        ordinal: source_id.parse().expect("required invariant"),
        name: name.into(),
        kind: String::new(),
        input_class: None,
        suppressed: false,
        parameters: BTreeMap::new(),
        dimension_properties: BTreeMap::new(),
        properties: BTreeMap::new(),
        text: None,
        content: Vec::new(),
    };
    let history = FeatureHistory {
        id: "history".into(),
        part_name: None,
        properties: BTreeMap::new(),
        content: Vec::new(),
        configurations: Vec::new(),
        features: vec![
            native_feature("plane-native", "2", "Front Plane"),
            native_feature("sketch-native", "7", "Sketch1"),
        ],
    };
    let feature = |id: &str, native_ref: &str, role| Node {
        id: FeatureId::mint(id).expect("identity grammar"),
        name: None,
        suppressed: false,
        native_ref: native_ref.into(),
        role,
        references: Vec::new(),
        repeats: None,
    };
    let mut features = vec![
        feature(
            "synthetic:test:id#plane",
            "plane-native",
            Role::Plane(Plane::Principal(
                crate::classification::PrincipalPlane::Front,
            )),
        ),
        feature(
            "synthetic:test:id#sketch",
            "sketch-native",
            Role::Sketch(None),
        ),
    ];
    let mut payload = vec![0; 100];
    payload.extend_from_slice(b"moCompRefPlane_c");
    payload.extend([0; 12]);
    payload.extend(2u32.to_le_bytes());
    payload.extend(0x6554_f1b8_u32.to_le_bytes());
    payload.extend([0, 0, 3, 0]);
    payload.extend([0; 27]);
    payload.extend(1.0f64.to_le_bytes());
    payload.extend([
        0x00, 0x00, 0x00, 0x04, 0x00, 0x00, 0x00, 0xf9, 0xff, 0xff, 0xff, 0x00, 0x00, 0x00, 0x00,
        0x65,
    ]);
    payload.extend([0; 32]);
    let mut point = marker("point", Some([0.001, 0.002]));
    point.feature_ref = Some("sketch-native".into());
    point.links = crate::records::SketchInputLinks::new(
        0,
        vec![SketchInputLink {
            local_id: 2,
            entity_ref: "curve".into(),
        }],
    );
    let mut curve = marker("curve", Some([0.003, 0.004]));
    curve.feature_ref = Some("sketch-native".into());
    curve = curve.with_test_position(1, curve.offset());
    curve = curve.with_test_position(curve.ordinal(), 200);
    curve.reclassify(SketchInputKind::LineOrCircle);
    let mut endpoint = marker("endpoint", Some([0.005, 0.006]));
    endpoint.feature_ref = Some("sketch-native".into());
    endpoint = endpoint.with_test_position(2, endpoint.offset());
    endpoint = endpoint.with_test_position(endpoint.ordinal(), 2);
    endpoint.links = point.links.clone();
    let mut arc = marker("arc", None);
    arc.feature_ref = Some("sketch-native".into());
    arc = arc.with_test_position(3, arc.offset());
    arc = arc.with_test_position(arc.ordinal(), 3);
    arc.reclassify(SketchInputKind::Arc);
    let mut arc_start = marker("arc-start", Some([0.001, 0.0]));
    arc_start.feature_ref = Some("sketch-native".into());
    arc_start = arc_start.with_test_position(4, arc_start.offset());
    arc_start = arc_start.with_test_position(arc_start.ordinal(), 4);
    arc_start.links = crate::records::SketchInputLinks::new(
        0,
        vec![SketchInputLink {
            local_id: 4,
            entity_ref: arc.id().to_string(),
        }],
    );
    let mut arc_end = marker("arc-end", Some([0.0, 0.001]));
    arc_end.feature_ref = Some("sketch-native".into());
    arc_end = arc_end.with_test_position(5, arc_end.offset());
    arc_end = arc_end.with_test_position(arc_end.ordinal(), 5);
    arc_end.links = arc_start.links.clone();
    let mut arc_center = marker("arc-center", Some([0.0, 0.0]));
    arc_center.feature_ref = Some("sketch-native".into());
    arc_center = arc_center.with_test_position(6, arc_center.offset());
    arc_center = arc_center.with_test_position(arc_center.ordinal(), 6);
    let triangle_point = |id: &str, ordinal, offset, coordinates_m| {
        let mut point = marker(id, Some(coordinates_m));
        point.feature_ref = Some("sketch-native".into());
        point = point.with_test_position(ordinal, point.offset());
        point = point.with_test_position(point.ordinal(), offset);
        point
    };
    let triangle_points = [
        triangle_point("triangle-point-0", 7, 7, [0.010, 0.011]),
        triangle_point("triangle-point-1", 8, 8, [0.020, 0.010]),
        triangle_point("triangle-point-2", 9, 9, [0.015, 0.020]),
    ];
    let triangle_line = |id: &str, ordinal, offset, first: &str, second: &str| {
        let mut line = marker(id, Some([0.0, 0.0]));
        line.feature_ref = Some("sketch-native".into());
        line = line.with_test_position(ordinal, line.offset());
        line = line.with_test_position(line.ordinal(), offset);
        line.reclassify(SketchInputKind::LineOrCircle);
        line.links = crate::records::SketchInputLinks::new(
            0,
            vec![
                SketchInputLink {
                    local_id: 10,
                    entity_ref: first.into(),
                },
                SketchInputLink {
                    local_id: 11,
                    entity_ref: second.into(),
                },
            ],
        );
        line
    };
    let triangle = [
        triangle_line("triangle-0", 10, 10, "triangle-point-0", "triangle-point-1"),
        triangle_line("triangle-1", 11, 11, "triangle-point-1", "triangle-point-2"),
        triangle_line("triangle-2", 12, 12, "triangle-point-2", "triangle-point-0"),
    ];
    let mut display_handle = marker("display-handle", Some([0.030, 0.030]));
    display_handle.feature_ref = Some("sketch-native".into());
    display_handle = display_handle.with_test_position(13, display_handle.offset());
    display_handle = display_handle.with_test_position(display_handle.ordinal(), 300);
    display_handle.reclassify(SketchInputKind::Arc);
    payload.resize(400, 0);
    let axis = 200;
    payload[axis..axis + 5].copy_from_slice(LEGACY_SKETCH_MARKER);
    payload[axis + 5..axis + 13].fill(0xff);
    payload[axis + 13..axis + 17].copy_from_slice(&(-1.0f32).to_le_bytes());
    payload[axis + 17..axis + 21].copy_from_slice(&2u32.to_le_bytes());
    payload[axis + 23..axis + 27].copy_from_slice(&[0x04, 0x00, 0x02, 0x00]);
    payload[axis + 27..axis + 29].copy_from_slice(&2u16.to_le_bytes());
    payload[axis + 31..axis + 39]
        .copy_from_slice(&[0x00, 0x00, 0x80, 0xbf, 0x00, 0x00, 0x0c, 0x00]);
    payload[axis + 48..axis + 56].copy_from_slice(&1.0f64.to_le_bytes());
    payload[axis + 56..axis + 58].copy_from_slice(&2u16.to_le_bytes());
    payload[axis + 58..axis + 60].copy_from_slice(&3u16.to_le_bytes());
    payload[axis + 64..axis + 72].copy_from_slice(&(-1.0f64).to_le_bytes());
    payload[axis + 74..axis + 76].copy_from_slice(&2u16.to_le_bytes());
    payload[axis + 84..axis + 89].copy_from_slice(LEGACY_SKETCH_MARKER);
    let lane = FeatureInputLane {
        id: "lane".into(),
        configuration: None,
        native_payload: payload.into(),
        classes: Vec::new(),
        names: vec![
            FeatureInputName {
                id: "plane-name".into(),
                parent: "lane".into(),
                ordinal: 0,
                offset: 0,
                value: "Front Plane".into(),
                object_id: ObjectId::from_value(2),
            },
            FeatureInputName {
                id: "sketch-name".into(),
                parent: "lane".into(),
                ordinal: 1,
                offset: 100,
                value: "Sketch1".into(),
                object_id: ObjectId::from_value(7),
            },
        ],
        scalars: Vec::new(),
        relation_bindings: Vec::new(),
        relation_instances: Vec::new(),
        body_selections: Vec::new(),
        edge_selections: Vec::new(),
        surface_selections: Vec::new(),
        generated_surface_identities: Vec::new(),
        references: Vec::new(),
        sketch_entities: vec![point, curve, endpoint, arc, arc_start, arc_end, arc_center]
            .into_iter()
            .chain(triangle_points)
            .chain(triangle)
            .chain([display_handle])
            .collect(),
    };
    let mut sketches = Vec::new();
    let mut entities = Vec::new();
    let histories = vec![history];
    let lanes = vec![lane];
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &arena,
        &cadmpeg_core::decode::DecodePolicy::service(),
    )
    .expect("marker profile fixture fits service policy");
    project_marker_backed_sketches(
        &ctx,
        &mut features,
        &mut sketches,
        MarkerSketchEntities {
            projected: &mut entities,
            held: &mut HeldMarkerGeometry::default(),
            texts: &mut Vec::new(),
        },
        crate::resolved_features::profiles::MarkerSources {
            histories: &histories,
            lanes: &lanes,
            solid: &crate::resolved_features::stream_readings::SolidEdges::default(),
        },
        &mut Vec::new(),
    )
    .expect("marker profile projection fits service policy");

    assert_eq!(sketches.len(), 1);
    assert_eq!(entities.len(), 13);
    assert!(matches!(*entities[0].geometry.definition(),
        SketchGeometryDefinition::Point { position }
            if position == Point2::new(1.0, 2.0)
    ));
    assert!(matches!(*entities[1].geometry.definition(),
        SketchGeometryDefinition::Line { start, end }
            if start == Point2::new(1.0, 2.0)
                && end == Point2::new(5.0, 6.0)
    ));
    assert!(!entities[0].construction);
    assert!(entities[1].construction);
    assert!(entities[2..].iter().all(|entity| !entity.construction));
    assert!(matches!(*entities[3].geometry.definition(),
        SketchGeometryDefinition::Arc {
            center,
            radius,
            start_angle,
            end_angle,
        } if center == Point2::new(0.0, 0.0)
            && radius.get() == 1.0
            && start_angle.get() == 0.0
            && end_angle.get() == std::f64::consts::FRAC_PI_2
    ));
    assert_eq!(sketches[0].profiles.len(), 1);
    assert_eq!(sketches[0].profiles[0].len(), 3);
    assert!(matches!(&features[1].role, Role::Sketch(Some(_))));
    let expected_sketch = sketches[0].id.clone();
    let mut configured_features = features.clone();
    configured_features[1].role = Role::Sketch(None);
    project_marker_backed_sketches(
        &ctx,
        &mut configured_features,
        &mut sketches,
        MarkerSketchEntities {
            projected: &mut entities,
            held: &mut HeldMarkerGeometry::default(),
            texts: &mut Vec::new(),
        },
        crate::resolved_features::profiles::MarkerSources {
            histories: &histories,
            lanes: &lanes,
            solid: &crate::resolved_features::stream_readings::SolidEdges::default(),
        },
        &mut Vec::new(),
    )
    .expect("configured marker profile projection fits service policy");
    assert_eq!(sketches.len(), 1);
    assert_eq!(entities.len(), 13);
    assert!(matches!(
        &configured_features[1].role,
        Role::Sketch(Some(sketch)) if sketch == &expected_sketch
    ));

    let compact_id = SketchId::mint("sldprt:model:sketch#compact:lane:7").unwrap();
    let mut compact_sketch = sketches[0].clone();
    compact_sketch.id = compact_id.clone();
    compact_sketch.profiles = crate::design_read::sketches::SketchProfiles::default();
    let source_entity = &entities[0];
    let compact_entity = SketchEntity::new(
        SketchEntityId::mint("synthetic:test:id#compact-entity").unwrap(),
        compact_id.clone(),
        source_entity.geometry.clone(),
    )
    .with_construction(source_entity.construction)
    .with_native_ref(source_entity.native_ref.clone())
    .with_geometry_ref(source_entity.geometry_ref.clone())
    .with_endpoint_refs(source_entity.endpoint_refs.clone());
    let mut replacement_features = features.clone();
    replacement_features[1].role = Role::Sketch(Some(compact_id));
    let mut replacement_sketches = vec![compact_sketch];
    let mut replacement_entities = vec![compact_entity];
    project_marker_backed_sketches(
        &ctx,
        &mut replacement_features,
        &mut replacement_sketches,
        MarkerSketchEntities {
            projected: &mut replacement_entities,
            held: &mut HeldMarkerGeometry::default(),
            texts: &mut Vec::new(),
        },
        crate::resolved_features::profiles::MarkerSources {
            histories: &histories,
            lanes: &lanes,
            solid: &crate::resolved_features::stream_readings::SolidEdges::default(),
        },
        &mut Vec::new(),
    )
    .expect("replacement marker profile projection fits service policy");
    assert_eq!(replacement_sketches.len(), 1);
    assert_eq!(replacement_sketches[0].id, expected_sketch);
    assert_eq!(replacement_entities.len(), 13);
    assert!(replacement_entities
        .iter()
        .all(|entity| entity.sketch == expected_sketch));

    // A text placed in the replaced compact sketch moves to the marker
    // sketch, anchored in its frame, and its off-plane position is charged
    // once.
    let compact_id = SketchId::mint("sldprt:model:sketch#compact:lane:7").unwrap();
    let mut compact_sketch = sketches[0].clone();
    compact_sketch.id = compact_id.clone();
    compact_sketch.profiles = crate::design_read::sketches::SketchProfiles::default();
    let mut text_features = features.clone();
    text_features[1].role = Role::Sketch(Some(compact_id.clone()));
    let mut text_sketches = vec![compact_sketch];
    let text_id = SketchEntityId::mint("sldprt:model:sketch-entity#markers:lane:text:101").unwrap();
    let mut texts = vec![crate::design_read::sketches::SketchText {
        id: text_id.clone(),
        sketch: compact_id,
        content: "Label A".to_owned(),
        format: None,
        anchor: Some(cadmpeg_ir::math::Point2::new(1.0, 2.0)),
        outline: None,
    }];
    let mut exact = crate::resolved_features::profiles::ExactProfiles::default();
    exact.texts.insert(
        "lane".to_owned(),
        vec![crate::carchive::reader::WalkedText {
            outline: std::sync::Arc::default(),
            characters: Vec::new(),
            at: 101,
            content: "Label A".to_owned(),
            position: [0.001, 0.002, 0.003],
            format: None,
            on_path: false,
        }],
    );
    let mut losses = Vec::new();
    crate::resolved_features::profiles::project_marker_backed_sketches_with_cache(
        crate::resolved_features::lane_cache::CachedLaneContext {
            exact: Some(&exact),
            ..Default::default()
        },
        &ctx,
        &mut text_features,
        &mut text_sketches,
        MarkerSketchEntities {
            projected: &mut Vec::new(),
            held: &mut HeldMarkerGeometry::default(),
            texts: &mut texts,
        },
        crate::resolved_features::profiles::MarkerSources {
            histories: &histories,
            lanes: &lanes,
            solid: &crate::resolved_features::stream_readings::SolidEdges::default(),
        },
        &mut losses,
    )
    .expect("text replacement projection fits service policy");
    assert_eq!(
        text_sketches
            .iter()
            .map(|sketch| &sketch.id)
            .collect::<Vec<_>>(),
        [&expected_sketch]
    );
    let [text] = texts.as_slice() else {
        panic!("one text: {texts:#?}")
    };
    assert_eq!(text.id, text_id);
    assert_eq!(text.sketch, expected_sketch);
    assert!(text.anchor.is_some());
    let notes = |code: crate::loss::SldprtLossCode| {
        losses
            .iter()
            .filter(|loss| loss.code == code.kind())
            .count()
    };
    assert_eq!(
        notes(crate::loss::SldprtLossCode::DesignSketchTextOffPlane),
        1,
        "{losses:#?}"
    );
    assert_eq!(
        notes(crate::loss::SldprtLossCode::SketchTextDropped),
        0,
        "{losses:#?}"
    );
}

#[test]
fn marker_backed_sketch_preserves_geometry_when_placement_is_unresolved() {
    let native_feature = NativeFeature {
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
    };
    let histories = vec![FeatureHistory {
        id: "history".into(),
        part_name: None,
        properties: BTreeMap::new(),
        content: Vec::new(),
        configurations: Vec::new(),
        features: vec![native_feature],
    }];
    let mut features = vec![Node {
        id: FeatureId::mint("synthetic:test:id#feature").expect("identity grammar"),
        name: Some("generated-profile".into()),
        suppressed: false,
        native_ref: "feature-native".into(),
        role: Role::Sketch(None),
        references: Vec::new(),
        repeats: None,
    }];
    let lanes = vec![FeatureInputLane {
        id: "lane".into(),
        configuration: None,
        native_payload: vec![0].into(),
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
        sketch_entities: vec![marker("point", Some([0.001, 0.002]))],
    }];
    let mut sketches = Vec::new();
    let mut entities = Vec::new();

    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &arena,
        &cadmpeg_core::decode::DecodePolicy::service(),
    )
    .expect("marker profile fixture fits service policy");
    project_marker_backed_sketches(
        &ctx,
        &mut features,
        &mut sketches,
        MarkerSketchEntities {
            projected: &mut entities,
            held: &mut HeldMarkerGeometry::default(),
            texts: &mut Vec::new(),
        },
        crate::resolved_features::profiles::MarkerSources {
            histories: &histories,
            lanes: &lanes,
            solid: &crate::resolved_features::stream_readings::SolidEdges::default(),
        },
        &mut Vec::new(),
    )
    .expect("marker profile projection fits service policy");

    assert_eq!(sketches.len(), 1);
    assert_eq!(sketches[0].placement, SketchPlacement::Unresolved {});
    assert!(matches!(entities.as_slice(), [entity] if matches!(
        entity.geometry.definition(), SketchGeometryDefinition::Point { position }
        if *position == Point2::new(1.0, 2.0)
    )));
    assert!(matches!(
        &features[0].role,
        Role::Sketch(Some(sketch))
            if sketch == &sketches[0].id
    ));
}

#[test]
fn marker_circle_fit_requires_one_circle_through_every_endpoint() {
    let points = [
        Point2::new(-2.0, 0.0),
        Point2::new(0.0, 2.0),
        Point2::new(2.0, 0.0),
        Point2::new(0.0, -2.0),
    ];
    assert_eq!(
        fitted_marker_circle(&points, EPS_FIT),
        Some((Point2::new(0.0, 0.0), 2.0))
    );
    let mut inconsistent = points;
    inconsistent[3] = Point2::new(0.0, -3.0);
    assert_eq!(fitted_marker_circle(&inconsistent, EPS_FIT), None);
    assert_eq!(fitted_marker_circle(&points[..2], EPS_FIT), None);
}

#[test]
fn connected_marker_arcs_use_their_shared_endpoint_circle() {
    let sketch = SketchId::mint("synthetic:test:id#sketch").unwrap();
    let point = |id: &str, position| {
        SketchEntity::new(
            SketchEntityId::mint(format!("synthetic:test:id#entity-{id}")).unwrap(),
            sketch.clone(),
            SketchGeometry::try_from(SketchGeometryDefinition::Point { position }).unwrap(),
        )
        .with_native_ref(Some(id.into()))
    };
    let arc = |id: &str, start: &str, end: &str| {
        SketchEntity::new(
            SketchEntityId::mint(format!("synthetic:test:id#entity-{id}")).unwrap(),
            sketch.clone(),
            SketchGeometry::native(
                cadmpeg_core::text::NonBlankString::new("sldprt:marker-geometry:2")
                    .expect("nonempty source identity"),
            ),
        )
        .with_native_ref(Some(id.into()))
        .with_endpoint_refs(vec![start.into(), end.into()])
    };
    let mut entities = vec![
        point("p0", Point2::new(0.0, -2.0)),
        point("p1", Point2::new(2.0, 0.0)),
        point("p2", Point2::new(0.0, 2.0)),
        arc("a0", "p0", "p1"),
        arc("a1", "p1", "p2"),
    ];

    resolve_connected_marker_arcs(&mut entities, EPS_ARC_CONNECT);

    for entity in &entities[3..] {
        assert!(matches!(*entity.geometry.definition(),
            SketchGeometryDefinition::Arc {
                center,
                radius: actual_radius,
                ..
            } if (center == Point2::new(0.0, 0.0)) && actual_radius.get() == 2.0
        ));
    }
    for entity in &mut entities[3..] {
        entity.endpoint_refs.reverse();
        entity.geometry = SketchGeometry::native(
            cadmpeg_core::text::NonBlankString::new("sldprt:marker-geometry:2")
                .expect("nonempty source identity"),
        );
    }
    resolve_connected_marker_arcs(&mut entities, EPS_ARC_CONNECT);
    assert!(entities[3..].iter().all(|entity| matches!(
        *entity.geometry.definition(),
        SketchGeometryDefinition::Arc { .. }
    )));
    assert_eq!(entities[3].endpoint_refs, ["p0", "p1"]);
    assert_eq!(entities[4].endpoint_refs, ["p1", "p2"]);
    entities.push(
        SketchEntity::new(
            SketchEntityId::mint("synthetic:test:id#entity-line").unwrap(),
            sketch,
            SketchGeometry::try_from(SketchGeometryDefinition::Line {
                start: Point2::new(0.0, 2.0),
                end: Point2::new(0.0, -2.0),
            })
            .unwrap(),
        )
        .with_native_ref(Some("line".into()))
        .with_endpoint_refs(vec!["p2".into(), "p0".into()]),
    );
    assert_eq!(closed_marker_profiles(&entities)[0].len(), 3);
    entities
        .last_mut()
        .expect("required invariant")
        .construction = true;
    assert!(closed_marker_profiles(&entities).is_empty());
    entities.push(
        SketchEntity::new(
            SketchEntityId::mint("synthetic:test:id#entity-circle").unwrap(),
            entities[0].sketch.clone(),
            SketchGeometry::try_from(SketchGeometryDefinition::Circle {
                center: Point2::new(0.0, 0.0),
                radius: Length::new(2.0).unwrap(),
            })
            .unwrap(),
        )
        .with_native_ref(Some("circle".into())),
    );
    assert_eq!(
        closed_marker_profiles(&entities),
        vec![vec![SketchEntityUse {
            entity: SketchEntityId::mint("synthetic:test:id#entity-circle").unwrap(),
            reversed: false,
        }]]
    );
}

#[test]
fn unowned_radial_records_do_not_override_complete_diameter_circles() {
    let sketch_id = SketchId::mint("synthetic:test:id#sketch").unwrap();
    let feature = super::sketch_node(Some(sketch_id.clone()), "feature-native");
    let mut sketches = vec![Sketch {
        id: sketch_id.clone(),
        name: None,
        configuration: None,
        placement: crate::design_read::sketches::SketchPlacement::try_resolved(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
        profiles: crate::design_read::sketches::SketchProfiles::default(),
        native_ref: Some("lane".into()),
    }];
    let parameter = |ordinal: u32, diameter: f64| Parameter {
        id: ParameterId::mint(format!("synthetic:test:id#parameter-{ordinal}"))
            .expect("identity grammar"),
        owner: Some(feature.id.clone()),
        name: format!("D{}", ordinal + 1),
        ordinal,
        expression: diameter.to_string(),
        value: Some(ParameterValue::Length(Length::new(diameter).unwrap())),
        display: Some(DimensionDisplay::Diameter),
        properties: BTreeMap::new(),
        pmi: None,
        native_ref: Some(format!("scalar-{ordinal}")),
        dependencies: Vec::new(),
    };
    let center = marker("center", Some([0.0, 0.0]));
    let mut first = marker("first", Some([0.005, 0.0]));
    first = first.with_test_position(first.ordinal(), 100);
    let mut second = marker("second", Some([0.0, 0.008]));
    second = second.with_test_position(second.ordinal(), 200);
    let mut native_payload = vec![0; 102];
    native_payload[..LEGACY_EXTENDED_SKETCH_MARKER.len()]
        .copy_from_slice(LEGACY_EXTENDED_SKETCH_MARKER);
    native_payload[5..13].fill(0xff);
    native_payload[13..17].copy_from_slice(&[0x00, 0x00, 0x80, 0xbf]);
    native_payload[17..21].copy_from_slice(&2u32.to_le_bytes());
    native_payload[23..31].copy_from_slice(&[0x04, 0x00, 0x02, 0x00, 0x01, 0x00, 0x01, 0x00]);
    native_payload[31..39].copy_from_slice(&[0x00, 0x00, 0x80, 0xbf, 0x00, 0x00, 0x04, 0x00]);
    native_payload[48..56].copy_from_slice(&1.0f64.to_le_bytes());
    native_payload[64..66].copy_from_slice(&1u16.to_le_bytes());
    native_payload[66..68].copy_from_slice(&1u16.to_le_bytes());
    native_payload[68..72].copy_from_slice(&1u32.to_le_bytes());
    native_payload[72..80].copy_from_slice(&(-1.0f64).to_le_bytes());
    native_payload[80..84].copy_from_slice(&1u32.to_le_bytes());
    let lane = FeatureInputLane {
        id: "lane".into(),
        configuration: None,
        native_payload: native_payload.into(),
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
        sketch_entities: vec![center, first, second],
    };
    let carrier = SketchEntity::new(
        SketchEntityId::mint("synthetic:test:id#carrier").unwrap(),
        sketch_id.clone(),
        SketchGeometry::native(
            cadmpeg_core::text::NonBlankString::new("sldprt:marker-geometry:0")
                .expect("nonempty source identity"),
        ),
    )
    .with_native_ref(Some("center".into()));
    let mut entities = vec![
        carrier,
        SketchEntity::new(
            SketchEntityId::mint("synthetic:test:id#first-entity").unwrap(),
            sketch_id.clone(),
            SketchGeometry::try_from(SketchGeometryDefinition::Point {
                position: Point2::new(5.0, 0.0),
            })
            .unwrap(),
        )
        .with_construction(true)
        .with_native_ref(Some("first".into())),
        SketchEntity::new(
            SketchEntityId::mint("synthetic:test:id#second-entity").unwrap(),
            sketch_id.clone(),
            SketchGeometry::try_from(SketchGeometryDefinition::Point {
                position: Point2::new(0.0, 8.0),
            })
            .unwrap(),
        )
        .with_construction(true)
        .with_native_ref(Some("second".into())),
    ];
    assert_eq!(
        crate::resolved_features::dimensions::extended_radial_circle_index(&lane.native_payload, 0,),
        Some(1)
    );

    let mut invalid_lane = lane.clone();
    let mut extra = marker("unowned-radial", Some([0.011, 0.0]));
    extra = extra.with_test_position(extra.ordinal(), 300);
    invalid_lane.sketch_entities.push(extra);
    let mut invalid_entities = entities.clone();
    let mut invalid_sketches = sketches.clone();
    project_marker_dimensioned_circles(
        &mut invalid_entities,
        &mut invalid_sketches,
        std::slice::from_ref(&feature),
        &[parameter(0, 10.0), parameter(1, 16.0)],
        std::slice::from_ref(&invalid_lane),
    )
    .unwrap();
    assert_eq!(invalid_entities.len(), 3);
    assert!(invalid_sketches[0].profiles.is_empty());

    project_marker_dimensioned_circles(
        &mut entities,
        &mut sketches,
        std::slice::from_ref(&feature),
        &[parameter(0, 10.0), parameter(1, 16.0)],
        std::slice::from_ref(&lane),
    )
    .unwrap();

    assert_eq!(entities.len(), 4);
    assert_eq!(sketches[0].profiles.len(), 2);
    assert!(entities.iter().any(|entity| matches!(
        *entity.geometry.definition(),
        SketchGeometryDefinition::Circle {
            center,
            radius: actual_radius
        } if (center == Point2::new(0.0, 0.0)) && actual_radius.get() == 5.0
    )));
    assert!(entities.iter().any(|entity| matches!(
        *entity.geometry.definition(),
        SketchGeometryDefinition::Circle {
            center,
            radius: actual_radius
        } if (center == Point2::new(0.0, 0.0)) && actual_radius.get() == 8.0
    )));
}

#[test]
fn dissected_child_classification_does_not_imply_profile_alias() {
    use crate::design_read::nodes::{Node, Role};
    let native_feature = |id: &str, name: &str, description: Option<&str>| NativeFeature {
        id: id.into(),
        parent: "history".into(),
        xml_tag: "Feature".into(),
        tree_parent: None,
        source_id: None,
        ordinal: 0,
        name: name.into(),
        kind: String::new(),
        input_class: Some("moProfileFeature_c".into()),
        suppressed: false,
        parameters: BTreeMap::new(),
        dimension_properties: BTreeMap::new(),
        properties: description
            .map(|description| {
                BTreeMap::from([(
                    cadmpeg_core::nonblank_literal!("Description"),
                    description.into(),
                )])
            })
            .unwrap_or_default(),
        text: None,
        content: Vec::new(),
    };
    let history = FeatureHistory {
        id: "history".into(),
        part_name: None,
        properties: BTreeMap::new(),
        content: Vec::new(),
        configurations: Vec::new(),
        features: vec![
            native_feature("owner-native", "Sketch", None),
            native_feature("child-native", "Sketch<3>", Some("Sketch<3>")),
            native_feature("multi-child-native", "Sketch<5>", Some("Sketch<5>")),
        ],
    };
    let owner = FeatureId::mint("synthetic:test:id#owner").unwrap();
    let node = |id: &str, native_ref: &str, references: Vec<FeatureId>, role| Node {
        id: FeatureId::mint(id).unwrap(),
        name: None,
        suppressed: false,
        native_ref: native_ref.into(),
        role,
        references,
        repeats: None,
    };
    let mut nodes = vec![
        node(
            "synthetic:test:id#owner",
            "owner-native",
            vec![],
            Role::Sketch(Some(SketchId::mint("synthetic:test:id#single").unwrap())),
        ),
        node(
            "synthetic:test:id#child",
            "child-native",
            vec![owner.clone()],
            Role::Sketch(None),
        ),
        node(
            "synthetic:test:id#multi-child",
            "multi-child-native",
            vec![],
            Role::Sketch(None),
        ),
    ];
    project_dissected_sketches(&mut nodes, &[history]);
    assert_eq!(nodes[1].role, Role::Dissected(owner));
    assert_eq!(nodes[2].role, Role::Sketch(None));
}

/// The `moCompRefPlane_c` record of the Front plane whose feature number is
/// `feature`: identifier `3` and no transform (`sldprt.md` §2).
fn front_plane_record(feature: u32) -> Vec<u8> {
    let mut record = b"moCompRefPlane_c".to_vec();
    record.extend([0; 12]);
    record.extend(feature.to_le_bytes());
    record.extend(0x6554_f1b8_u32.to_le_bytes());
    record.extend([0, 0, 3, 0]);
    record.extend([0; 27]);
    record.extend(1.0f64.to_le_bytes());
    record.extend([
        0x00, 0x00, 0x00, 0x04, 0x00, 0x00, 0x00, 0xf9, 0xff, 0xff, 0xff, 0x00, 0x00, 0x00, 0x00,
        0x65,
    ]);
    record.extend([0; 32]);
    record
}

/// A component frame record whose plane has normal `-Y` through
/// `(0, 0, -31)` mm.
fn component_frame_record() -> Vec<u8> {
    let mut record = vec![0; 138];
    record[..4].copy_from_slice(&89u32.to_le_bytes());
    record[14] = 1;
    for (index, value) in [
        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, -1.0, 0.0, 0.0, 0.0, -0.031, 1.0,
    ]
    .into_iter()
    .enumerate()
    {
        let offset = 15 + index * 8;
        record[offset..offset + 8].copy_from_slice(&f64::to_le_bytes(value));
    }
    record[122..126].copy_from_slice(&4u32.to_le_bytes());
    record[126..130].copy_from_slice(&[0xff; 4]);
    record
}

/// The origin and normal of the configuration-object sketch of `Sketch1`.
/// The main lane places the sketch on a plane with origin `(0, 31, 0)` mm
/// and normal `+Y`. The configuration lane holds a Front plane record and,
/// where `config_named`, an object-name record of `Sketch1` too.
fn configuration_object_sketch_frame(config_named: bool) -> (Point3, Vector3) {
    const MAIN: &str = "sldprt:feature-input:resolved-features#1";
    const CONFIG: &str = "sldprt:feature-input:config-objects#1";
    let native_feature = |id: &str, source: u32, name: &str, xml_tag: &str| NativeFeature {
        id: id.into(),
        parent: "history".into(),
        xml_tag: xml_tag.into(),
        tree_parent: None,
        source_id: FeatureSource::from_value(source),
        ordinal: source,
        name: name.into(),
        kind: String::new(),
        input_class: None,
        suppressed: false,
        parameters: BTreeMap::new(),
        dimension_properties: BTreeMap::new(),
        properties: BTreeMap::new(),
        text: None,
        content: Vec::new(),
    };
    let histories = vec![FeatureHistory {
        id: "history".into(),
        part_name: None,
        properties: BTreeMap::new(),
        content: Vec::new(),
        configurations: Vec::new(),
        features: vec![
            native_feature("top-native", 1, "Top Plane", "Feature"),
            native_feature("front-native", 2, "Front Plane", "Feature"),
            native_feature("sketch-native", 7, "Sketch1", "Sketch"),
        ],
    }];
    let node = |id: &str, native_ref: &str, role| Node {
        id: FeatureId::mint(id).expect("identity grammar"),
        name: None,
        suppressed: false,
        native_ref: native_ref.into(),
        role,
        references: Vec::new(),
        repeats: None,
    };
    let mut features = vec![
        node(
            "synthetic:test:id#top",
            "top-native",
            Role::Plane(Plane::Principal(crate::classification::PrincipalPlane::Top)),
        ),
        node(
            "synthetic:test:id#front",
            "front-native",
            Role::Plane(Plane::Principal(
                crate::classification::PrincipalPlane::Front,
            )),
        ),
        node(
            "synthetic:test:id#sketch",
            "sketch-native",
            Role::Sketch(None),
        ),
    ];
    let name = |lane: &str, ordinal, offset, value: &str, object| FeatureInputName {
        id: format!("{lane}-name-{ordinal}"),
        parent: lane.into(),
        ordinal,
        offset,
        value: value.into(),
        object_id: ObjectId::from_value(object),
    };
    let lane = |id: &str, payload: Vec<u8>, names, sketch_entities| FeatureInputLane {
        id: id.into(),
        configuration: None,
        native_payload: payload.into(),
        classes: Vec::new(),
        names,
        scalars: Vec::new(),
        relation_bindings: Vec::new(),
        relation_instances: Vec::new(),
        body_selections: Vec::new(),
        edge_selections: Vec::new(),
        surface_selections: Vec::new(),
        generated_surface_identities: Vec::new(),
        references: Vec::new(),
        sketch_entities,
    };
    let mut main_payload = vec![0; 100];
    main_payload.extend(component_frame_record());
    main_payload.resize(400, 0);
    let main = lane(
        MAIN,
        main_payload,
        vec![
            name(MAIN, 0, 0, "Top Plane", 1),
            name(MAIN, 1, 50, "Sketch1", 7),
        ],
        Vec::new(),
    );
    let mut config_payload = front_plane_record(2);
    config_payload.resize(400, 0);
    let config_marker = |id: &str, ordinal, offset, coordinates_m: [f64; 2]| {
        let mut marker = crate::records::SketchInputEntity::new(
            String::from(id),
            String::from(CONFIG),
            ordinal,
            offset,
            SketchInputKind::Point,
        );
        marker.feature_ref = Some("sketch-native".into());
        marker.coordinates_m = cadmpeg_ir::units::FiniteVector::new(coordinates_m);
        marker
    };
    let point = config_marker;
    let line = |id: &str, ordinal, offset, first: &str, second: &str| {
        let mut line = config_marker(id, ordinal, offset, [0.0, 0.0]);
        line.reclassify(SketchInputKind::LineOrCircle);
        line.links = crate::records::SketchInputLinks::new(
            0,
            vec![
                SketchInputLink {
                    local_id: 10,
                    entity_ref: first.into(),
                },
                SketchInputLink {
                    local_id: 11,
                    entity_ref: second.into(),
                },
            ],
        );
        line
    };
    let config = lane(
        CONFIG,
        config_payload,
        if config_named {
            vec![name(CONFIG, 0, 150, "Sketch1", 7)]
        } else {
            Vec::new()
        },
        vec![
            point("corner-0", 0, 200, [0.010, 0.011]),
            point("corner-1", 1, 201, [0.020, 0.010]),
            point("corner-2", 2, 202, [0.015, 0.020]),
            line("side-0", 3, 203, "corner-0", "corner-1"),
            line("side-1", 4, 204, "corner-1", "corner-2"),
            line("side-2", 5, 205, "corner-2", "corner-0"),
        ],
    );
    let lanes = vec![main, config];
    let mut sketches = Vec::new();
    let mut entities = Vec::new();
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &arena,
        &cadmpeg_core::decode::DecodePolicy::service(),
    )
    .expect("marker profile fixture fits service policy");
    project_marker_backed_sketches(
        &ctx,
        &mut features,
        &mut sketches,
        MarkerSketchEntities {
            projected: &mut entities,
            held: &mut HeldMarkerGeometry::default(),
            texts: &mut Vec::new(),
        },
        crate::resolved_features::profiles::MarkerSources {
            histories: &histories,
            lanes: &lanes,
            solid: &crate::resolved_features::stream_readings::SolidEdges::default(),
        },
        &mut Vec::new(),
    )
    .expect("marker profile projection fits service policy");

    let placed = sketches
        .iter()
        .find(|sketch| sketch.native_ref.as_deref() == Some(CONFIG))
        .and_then(Sketch::resolved_placement)
        .expect("the configuration-object sketch is placed");
    (placed.0.get(), placed.1.get())
}

#[test]
fn a_configuration_object_sketch_takes_the_frame_of_its_main_lane_object() {
    assert_eq!(
        configuration_object_sketch_frame(false),
        (Point3::new(0.0, 31.0, 0.0), Vector3::new(0.0, 1.0, 0.0))
    );
}

#[test]
fn a_named_configuration_object_sketch_takes_the_frame_of_its_main_lane_object() {
    assert_eq!(
        configuration_object_sketch_frame(true),
        (Point3::new(0.0, 31.0, 0.0), Vector3::new(0.0, 1.0, 0.0))
    );
}
