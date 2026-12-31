use crate::classification::PrincipalPlane;
use crate::records::{Feature, FeatureInputLane, FeatureInputName, FeatureSource, ObjectId};
use crate::resolved_features::curves::{sketch_plane_frames, SketchPlaneUAxisSource};
use crate::resolved_features::datums::{Datums, Plane, PlaneFace};
use crate::resolved_features::stream_votes::StreamVotes;
use crate::test_support::history::history;
use crate::test_support::records::history_feature;
use cadmpeg_core::mfc_string::MARKER as STRING_MARKER;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::Length;
use cadmpeg_test_support::bytes::push_fields;
use std::collections::BTreeMap;

const EPS_VALUE: f64 = 1.0e-9;
const EPS_COORD: f64 = 1.0e-9;

fn top_offset_plane_frame(
    stored: Option<(&str, &str)>,
) -> Option<crate::resolved_features::curves::SketchPlaneFrame> {
    use crate::design_read::nodes::{Node, Plane as NodePlane, PlaneReference, Role};
    use crate::history::literals::parse_vector3;

    let native = |id: &str, source: &str| Feature {
        id: id.into(),
        parent: "history".into(),
        xml_tag: "Feature".into(),
        tree_parent: None,
        source_id: Some(FeatureSource::try_from(source).expect("test feature source id")),
        ordinal: source.parse().expect("required invariant"),
        name: id.to_string(),
        kind: String::new(),
        input_class: None,
        suppressed: false,
        parameters: BTreeMap::new(),
        dimension_properties: BTreeMap::new(),
        properties: BTreeMap::new(),
        text: None,
        content: Vec::new(),
    };
    let plane_id = FeatureId::mint("synthetic:test:id#plane").expect("identity grammar");
    let node = |id, native_ref: &str, role| Node {
        id,
        name: None,
        suppressed: false,
        native_ref: native_ref.into(),
        role,
        references: Vec::new(),
        repeats: None,
    };
    let features = vec![
        node(
            plane_id.clone(),
            "plane-native",
            Role::Plane(NodePlane::Principal(PrincipalPlane::Top)),
        ),
        node(
            FeatureId::mint("synthetic:test:id#offset").expect("identity grammar"),
            "offset-native",
            Role::Plane(NodePlane::Offset {
                reference: Some(PlaneReference::Feature(plane_id)),
                distance: Length::new(3.0).unwrap(),
                stored: stored.and_then(|(normal, u_axis)| {
                    Some((parse_vector3(normal)?, parse_vector3(u_axis)?))
                }),
            }),
        ),
    ];
    let history = crate::records::FeatureHistory {
        id: "history".into(),
        part_name: None,
        properties: BTreeMap::new(),
        content: Vec::new(),
        configurations: Vec::new(),
        features: vec![native("plane-native", "3"), native("offset-native", "549")],
    };

    sketch_plane_frames(&features, &[history])
        .get(&549)
        .copied()
}

fn top_offset_frame_with_u_axis(
    u_axis: cadmpeg_ir::math::Vector3,
) -> crate::resolved_features::curves::SketchPlaneFrame {
    crate::resolved_features::curves::SketchPlaneFrame {
        origin: Point3::new(0.0, 3.0, 0.0),
        normal: cadmpeg_ir::math::Vector3::new(0.0, 1.0, 0.0),
        u_axis,
        u_axis_source: SketchPlaneUAxisSource::Native,
        principal: None,
    }
}

#[test]
fn offset_plane_frame_translates_its_reference_frame() {
    assert_eq!(
        top_offset_plane_frame(None),
        Some(top_offset_frame_with_u_axis(
            cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0)
        ))
    );
}

#[test]
fn offset_plane_frame_keeps_the_source_u_axis_for_an_opposite_or_tilted_stored_frame() {
    for stored in [("0,-1,0", "0,0,1"), ("0,1,0", "0,0.5,1")] {
        assert_eq!(
            top_offset_plane_frame(Some(stored)),
            Some(top_offset_frame_with_u_axis(
                cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0)
            ))
        );
    }
}

/// A name record with `token`, the UTF-16 `name`, and its object identifier
/// field left to the caller.
fn name_record(token: u16, name: &str) -> Vec<u8> {
    let mut record = token.to_le_bytes().to_vec();
    record.extend_from_slice(&STRING_MARKER);
    record.push(u8::try_from(name.encode_utf16().count()).unwrap());
    for unit in name.encode_utf16() {
        record.extend_from_slice(&unit.to_le_bytes());
    }
    record
}

/// An offset reference-plane object named `Plane9`: the plane's own bytes
/// end with ten zero bytes, a plane-data class token and the data head with
/// `point` (metres), the Front normal and flag `0`; the plane's `D1`
/// parameter object stores `stored` metres behind the 18-byte header, where
/// `stored` is given.
fn offset_plane_lane(point: [f64; 3], stored: Option<f64>) -> FeatureInputLane {
    let mut payload = name_record(0x8040, "Plane9");
    payload.extend_from_slice(&[0x11; 40]);
    payload.extend_from_slice(&[0; 10]);
    payload.extend_from_slice(&0x8123_u16.to_le_bytes());
    for value in point.into_iter().chain([0.0, 0.0, 1.0]) {
        payload.extend_from_slice(&value.to_le_bytes());
    }
    payload.push(0);
    payload.extend_from_slice(&[0x22; 64]);
    let d1 = payload.len();
    let mut names = vec![FeatureInputName {
        id: "plane".into(),
        parent: "lane".into(),
        ordinal: 0,
        offset: 0,
        object_id: ObjectId::from_value(9),
        value: "Plane9".into(),
    }];
    if let Some(stored) = stored {
        payload.extend_from_slice(&name_record(0x8041, "D1"));
        payload.extend_from_slice(crate::resolved_features::COMPACT_SCALAR_HEADER);
        payload.extend_from_slice(&stored.to_le_bytes());
        payload.extend_from_slice(&[0, 0, 0, 0x37, 0x01, 0, 0]);
        names.push(FeatureInputName {
            id: "d1".into(),
            parent: "lane".into(),
            ordinal: 1,
            offset: u64::try_from(d1).unwrap(),
            object_id: None,
            value: "D1".into(),
        });
    }
    payload.extend_from_slice(&[0; 32]);
    FeatureInputLane {
        id: "lane".into(),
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
        sketch_entities: Vec::new(),
    }
}

fn stored_offset_plane(
    lane: FeatureInputLane,
    display: &str,
    unit: Option<cadmpeg_ir::design::units::UnitSymbol>,
) -> (Plane, f64) {
    let mut plane = Feature {
        id: "plane".into(),
        parent: "history".into(),
        xml_tag: "Feature".into(),
        tree_parent: None,
        source_id: FeatureSource::from_value(9),
        ordinal: 4,
        name: "Plane9".into(),
        kind: "Plane".into(),
        input_class: Some("moRefPlane_c".into()),
        suppressed: false,
        parameters: BTreeMap::new(),
        dimension_properties: BTreeMap::new(),
        properties: BTreeMap::new(),
        text: None,
        content: Vec::new(),
    };
    plane
        .parameters
        .insert(cadmpeg_core::nonblank_literal!("D1"), display.into());
    let mut histories = vec![crate::records::FeatureHistory {
        id: "history".into(),
        part_name: None,
        properties: BTreeMap::new(),
        content: Vec::new(),
        configurations: Vec::new(),
        features: vec![plane],
    }];
    let mut datums = Datums {
        planes: super::super::reference_planes(
            &histories,
            &[lane],
            unit,
            &mut StreamVotes::default(),
        )
        .unwrap(),
        ..Datums::default()
    };
    datums.state_distances(&mut histories);
    let distance = crate::history::literals::parse_dimension_display_length(
        &histories[0].features[0].parameters["D1"],
    )
    .unwrap();
    (datums.planes.remove("plane").unwrap(), distance.get())
}

#[test]
fn offset_plane_takes_the_distance_its_d1_object_stores() {
    use cadmpeg_ir::design::units::UnitSymbol;
    for (display, unit) in [("0.49", UnitSymbol::In), ("12.35", UnitSymbol::Mm)] {
        let lane = offset_plane_lane([0.001, 0.002, -0.012_345], Some(0.012_345));
        let (plane, distance) = stored_offset_plane(lane, display, Some(unit));
        let stored = plane.d1.unwrap().get();
        assert!((stored - 12.345).abs() <= EPS_VALUE, "{display}");
        assert!((distance - 12.345).abs() <= EPS_VALUE, "{display}");
        assert!(!plane.displayed);
        let (point, normal) = plane.head.unwrap();
        assert!((point.z + 12.345).abs() <= EPS_COORD && (point.x - 1.0).abs() <= EPS_COORD);
        assert_eq!(normal, Vector3::new(0.0, 0.0, 1.0));
    }
}

#[test]
fn offset_plane_rejects_a_stored_value_its_display_does_not_show() {
    let lane = offset_plane_lane([0.0, 0.0, 0.006], Some(0.02));
    let (plane, distance) =
        stored_offset_plane(lane, "6", Some(cadmpeg_ir::design::units::UnitSymbol::Mm));
    assert!((plane.d1.unwrap().get() - 6.0).abs() <= EPS_VALUE);
    assert!((distance - 6.0).abs() <= EPS_VALUE);
    assert!(plane.displayed);
}

/// The record of a legacy alias that names the face `identity` of object 31.
fn face_alias(identity: u32) -> Vec<u8> {
    let mut record = Vec::new();
    push_fields(&mut record, "23 81 u32:2 00*39 ff*16 00*8 u32:2");
    record.extend_from_slice(&identity.to_le_bytes());
    push_fields(
        &mut record,
        "00 00 03 00 00 00 01 00*7 u32:31 00*4 u32:3 00*4 c7 cf ff ff c7 cf ff ff",
    );
    record
}

#[test]
fn streams_that_name_one_face_at_other_places_agree() {
    let stream = |id: &str, pad: usize, identity| {
        let mut lane = offset_plane_lane([0.0, 0.0, 0.006], Some(0.006));
        lane.id = id.into();
        let mut payload = lane.native_payload.to_vec();
        payload.resize(payload.len() + pad, 0x33);
        payload.extend(face_alias(identity));
        lane.native_payload = payload.into();
        lane
    };
    for (second, assumed) in [(7, false), (8, true)] {
        let lanes = [stream("0", 4, 7), stream("1", 12, second)];
        let histories = [history(vec![Feature {
            source_id: FeatureSource::from_value(9),
            input_class: Some("moRefPlane_c".into()),
            ..history_feature("plane", "Plane9", "Plane", None)
        }])];
        let mut votes = StreamVotes::default();
        let planes = super::super::reference_planes(&histories, &lanes, None, &mut votes).unwrap();
        let face = PlaneFace::Alias {
            identity: 7,
            owner: 31,
        };
        assert_eq!(planes["plane"].face, Some(face));
        assert_eq!(votes.loss().is_some(), assumed);
    }
}
