//! Tests for the `holes` module.

use crate::test_support::design::{line_entity, project_marker_sketches};
use crate::test_support::history::history;
use crate::test_support::records::history_feature;
use cadmpeg_test_support::bytes::{push_fields, set_fields};
use cadmpeg_test_support::ids::mint;
use std::collections::BTreeMap;

use crate::design_read::sketches::SketchEntity;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::math::Point2;

use crate::records::FeatureSource;
use crate::records::ObjectId;
use crate::records::{
    FeatureHistory, FeatureInputGeneratedSurfaceIdentity, FeatureInputLane, FeatureInputName,
};

fn profile_reference_plane_payload(with_component_frame: bool) -> Vec<u8> {
    let mut payload = b"moCompRefPlane_c".to_vec();
    push_fields(
        &mut payload,
        "00*11 u32:2 u32:19 00 00 03 00 00*27 f64:1.0 00 00 00 04 00 00 00 f9 ff ff ff 00 00 \
             00 00 65 00*4",
    );
    if with_component_frame {
        let mut component = [0u8; 138];
        component[..4].copy_from_slice(&2u32.to_le_bytes());
        component[14] = 1;
        for (index, value) in [
            0.0f64, 1.0, 0.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0,
        ]
        .into_iter()
        .enumerate()
        {
            let offset = 15 + index * 8;
            component[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
        }
        component[122..126].copy_from_slice(&4u32.to_le_bytes());
        component[126..130].copy_from_slice(&[0xff; 4]);
        payload.extend(component);
    }
    payload
}

fn native_history() -> FeatureHistory {
    history(vec![crate::records::Feature {
        xml_tag: "HoleWizard".into(),
        source_id: FeatureSource::from_value(7),
        ..history_feature("native-hole", "Hole", "HoleWizard", Some("moHoleWzd_c"))
    }])
}

fn lane() -> FeatureInputLane {
    let identity = |ordinal| FeatureInputGeneratedSurfaceIdentity {
        id: format!("identity-{ordinal}"),
        parent: "lane".into(),
        ordinal,
        offset: u64::from(ordinal),
        type_prefix: [0xc3, 0x80, 0xc5, 0].into(),
        feature_source_id: 7_u32.try_into().unwrap(),
        local_identity: 2,
        components: Vec::new(),
    };
    FeatureInputLane {
        id: "lane".into(),
        configuration: None,
        native_payload: Vec::new().into(),
        classes: Vec::new(),
        names: Vec::new(),
        scalars: Vec::new(),
        relation_bindings: Vec::new(),
        relation_instances: Vec::new(),
        body_selections: Vec::new(),
        edge_selections: Vec::new(),
        surface_selections: Vec::new(),
        generated_surface_identities: vec![identity(0), identity(1)],
        references: Vec::new(),
        sketch_entities: Vec::new(),
    }
}

fn lane_with_position_reference(position_source: u32) -> FeatureInputLane {
    let mut lane = lane();
    lane.native_payload.resize(200, 0);
    lane.names.push(FeatureInputName {
        id: "hole-name".into(),
        parent: "lane".into(),
        ordinal: 0,
        offset: 0,
        value: "Hole".into(),
        object_id: ObjectId::from_value(7),
    });
    let trailer = 6 + "Hole".encode_utf16().count() * 2;
    set_fields(
        &mut lane.native_payload[trailer..],
        "00 00 00 00 00 00 00 40 u32:7 @48 00 c0",
    );
    lane.native_payload[trailer + 50..trailer + 54].copy_from_slice(&position_source.to_le_bytes());
    lane
}

/// A hole position sketch whose own lane holds its point marker and no plane
/// record, and whose object in a second lane holds a principal-plane
/// component record naming Top (`sldprt.md` §2). The marker lane gives the
/// sketch no frame, so its frame comes from the frame table of all lanes.
/// Returns the native history, the two lanes and the position sketch
/// feature.
fn table_top_position_sketch() -> (
    FeatureHistory,
    Vec<FeatureInputLane>,
    crate::design_read::nodes::Node,
) {
    let mut history = native_history();
    history.features.push(crate::records::Feature {
        id: "native-position-sketch".into(),
        parent: "history".into(),
        xml_tag: "Sketch".into(),
        tree_parent: None,
        source_id: FeatureSource::from_value(6),
        ordinal: 1,
        name: "Position".into(),
        kind: "Sketch".into(),
        input_class: Some("moProfileFeature_c".into()),
        suppressed: false,
        parameters: BTreeMap::default(),
        dimension_properties: BTreeMap::default(),
        properties: BTreeMap::default(),
        text: None,
        content: Vec::new(),
    });

    let mut record_lane = lane_with_position_reference(6);
    let mut payload = record_lane.native_payload.to_vec();
    payload.extend(profile_reference_plane_payload(false));
    let position_start = payload.len();
    let mut component = [0u8; 138];
    set_fields(&mut component, "u32:3 @10 u32:2 01");
    for (index, value) in [1.0f64, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, -1.0, 0.0]
        .into_iter()
        .chain([0.0, 0.0, 0.0, 1.0])
        .enumerate()
    {
        let offset = 15 + index * 8;
        component[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
    }
    component[122..126].copy_from_slice(&4u32.to_le_bytes());
    component[126..130].fill(0xff);
    payload.extend(component);
    record_lane.native_payload = payload.into();
    record_lane.names.push(FeatureInputName {
        id: "position-name".into(),
        parent: "lane".into(),
        ordinal: 1,
        offset: cadmpeg_core::decode::u64_from_index(position_start),
        value: "Position".into(),
        object_id: ObjectId::from_value(6),
    });

    let mut marker_lane = lane();
    marker_lane.id = "marker-lane".into();
    marker_lane.native_payload = vec![0].into();
    marker_lane.generated_surface_identities.clear();
    let mut point = crate::records::SketchInputEntity::new(
        "authored-point",
        "marker-lane",
        0,
        0,
        crate::records::SketchInputKind::Point,
    );
    point.feature_ref = Some("native-position-sketch".into());
    point = point.with_test_identity(Some(1), None);
    point.coordinates_m = cadmpeg_ir::scalar::FiniteVector::new([0.002, 0.003]);
    marker_lane.sketch_entities.push(point);

    let position = crate::design_read::nodes::Node {
        id: mint::<FeatureId>("synthetic:test:id#position-sketch"),
        name: Some("Position".into()),
        suppressed: false,
        native_ref: "native-position-sketch".into(),
        role: crate::design_read::nodes::Role::Sketch(None),
        references: Vec::new(),
        repeats: None,
    };
    (history, vec![record_lane, marker_lane], position)
}

fn profile_line(sketch: &SketchId, ordinal: usize, start: Point2, end: Point2) -> SketchEntity {
    line_entity(
        format!("synthetic:test:id#profile-line-{ordinal}"),
        sketch,
        start,
        end,
    )
}

mod axial_profile;
mod feature_ranges;
mod position;
mod sketch_plane_pointers;
mod writer;

#[test]
fn thread_major_diameter_requires_diameter_mark_not_radius_or_garbage() {
    let mut hole = crate::records::Feature {
        xml_tag: "HoleWizard".into(),
        source_id: FeatureSource::from_value(1),
        ..history_feature("hole", "Hole", "HoleWizard", Some("moHoleWzd_c"))
    };
    hole.parameters.insert(
        cadmpeg_core::text::NonBlankString::new("Diameter").unwrap(),
        "R10".into(),
    );
    hole.parameters.insert(
        cadmpeg_core::text::NonBlankString::new("DrillPointAngle").unwrap(),
        "118deg".into(),
    );
    hole.parameters.insert(
        cadmpeg_core::text::NonBlankString::new("ThreadDepth").unwrap(),
        "12mm".into(),
    );
    hole.parameters.insert(
        cadmpeg_core::text::NonBlankString::new("ThreadMajorDiameter").unwrap(),
        "12mm".into(),
    );
    assert!(
        super::thread_major_diameter(&hole, None, || None).is_none(),
        "radius mark on Diameter must not be accepted as a hole diameter"
    );

    hole.parameters.insert(
        cadmpeg_core::text::NonBlankString::new("Diameter").unwrap(),
        "Ø10".into(),
    );
    assert!(
        super::thread_major_diameter(&hole, None, || None).is_some(),
        "the same hole with a diameter mark states its thread"
    );
    hole.parameters.insert(
        cadmpeg_core::text::NonBlankString::new("ThreadMajorDiameter").unwrap(),
        "R12".into(),
    );
    assert!(
        super::thread_major_diameter(&hole, None, || None).is_none(),
        "radius mark on ThreadMajorDiameter must not be accepted"
    );
}
