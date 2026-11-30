//! Tests for the `holes` module.

use std::collections::BTreeMap;

use crate::design_read::sketches::{SketchEntity, SketchGeometry, SketchGeometryDefinition};
use cadmpeg_ir::features::{holes::HoleKind, FeatureDefinition, FeatureId, FeatureOperation};
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, Surface, SurfaceGeometry};
use cadmpeg_ir::ids::SurfaceId;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::sketches::{SketchEntityId, SketchId};

use crate::records::FeatureSource;
use crate::records::ObjectId;
use crate::records::{
    FeatureHistory, FeatureInputGeneratedSurfaceIdentity, FeatureInputLane, FeatureInputName,
};

fn profile_reference_plane_payload(with_component_frame: bool) -> Vec<u8> {
    let mut payload = b"moCompRefPlane_c".to_vec();
    payload.extend([0; 11]);
    payload.extend(2u32.to_le_bytes());
    payload.extend(19u32.to_le_bytes());
    payload.extend([0, 0, 3, 0]);
    payload.extend([0; 27]);
    payload.extend(1.0f64.to_le_bytes());
    payload.extend([
        0x00, 0x00, 0x00, 0x04, 0x00, 0x00, 0x00, 0xf9, 0xff, 0xff, 0xff, 0x00, 0x00, 0x00, 0x00,
        0x65,
    ]);
    payload.extend([0; 4]);
    if with_component_frame {
        let mut component = [0u8; 138];
        component[..4].copy_from_slice(&2u32.to_le_bytes());
        component[14] = 1;
        for (index, value) in [
            0.0f64, 0.0, 1.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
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

fn model_hole() -> cadmpeg_ir::features::Feature {
    cadmpeg_ir::features::Feature {
        product_definition: None,
        id: FeatureId::mint("synthetic:test:id#hole").expect("identity grammar"),
        ordinal: 0,
        name: Some("Hole".into()),
        suppressed: Some(false),
        dependencies: cadmpeg_ir::features::selections::DistinctMembers::default(),
        source_properties: BTreeMap::default(),
        source_tag: None,
        source_text: None,
        source_content: cadmpeg_ir::features::FeatureContent::default(),
        evaluation: cadmpeg_ir::features::evaluation::FeatureEvaluation::from_definition(
            FeatureDefinition::Operation(FeatureOperation::Hole {
                profile: None,
                profile_filter: None,
                face: None,
                direction: None,
                placements: None,
                shape: cadmpeg_ir::features::holes::HoleShape::new(
                    cadmpeg_ir::features::holes::HoleConstruction::form(HoleKind::Simple),
                    None,
                    Some(cadmpeg_ir::scalar::PositiveLength::new(4.0).unwrap()),
                )
                .unwrap(),
                extent: None,
                bottom: None,
                taper_angle: None,
                allow_multi_profile_faces: None,
            }),
        ),
        native_ref: Some("native-hole".into()),
    }
}

fn native_history() -> FeatureHistory {
    FeatureHistory {
        id: "history".into(),
        part_name: None,
        properties: BTreeMap::default(),
        content: Vec::new(),
        configurations: Vec::new(),
        features: vec![crate::records::Feature {
            id: "native-hole".into(),
            parent: "history".into(),
            xml_tag: "HoleWizard".into(),
            tree_parent: None,
            source_id: FeatureSource::from_value(7),
            ordinal: 0,
            name: "Hole".into(),
            kind: "HoleWizard".into(),
            input_class: Some("moHoleWzd_c".into()),
            suppressed: false,
            parameters: BTreeMap::default(),
            dimension_properties: BTreeMap::default(),
            properties: BTreeMap::default(),
            text: None,
            content: Vec::new(),
        }],
    }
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
    lane.native_payload[trailer..trailer + 8].copy_from_slice(&[0, 0, 0, 0, 0, 0, 0, 0x40]);
    lane.native_payload[trailer + 8..trailer + 12].copy_from_slice(&7u32.to_le_bytes());
    lane.native_payload[trailer + 48..trailer + 50].copy_from_slice(&[0, 0xc0]);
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
    cadmpeg_ir::features::Feature,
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
    component[..4].copy_from_slice(&3u32.to_le_bytes());
    component[10..14].copy_from_slice(&2u32.to_le_bytes());
    component[14] = 1;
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
    point.coordinates_m = cadmpeg_ir::units::FiniteVector::new([0.002, 0.003]);
    marker_lane.sketch_entities.push(point);

    let position = cadmpeg_ir::features::Feature {
        product_definition: None,
        id: FeatureId::mint("synthetic:test:id#position-sketch").expect("identity grammar"),
        ordinal: 1,
        name: Some("Position".into()),
        suppressed: Some(false),
        dependencies: cadmpeg_ir::features::selections::DistinctMembers::default(),
        source_properties: BTreeMap::default(),
        source_tag: None,
        source_text: None,
        source_content: cadmpeg_ir::features::FeatureContent::default(),
        evaluation: cadmpeg_ir::features::evaluation::FeatureEvaluation::from_definition(
            FeatureDefinition::Operation(FeatureOperation::Sketch {
                sketch: cadmpeg_ir::features::SketchFeatureBinding::Planar(None),
            }),
        ),
        native_ref: Some("native-position-sketch".into()),
    };
    (history, vec![record_lane, marker_lane], position)
}

/// Runs the marker-backed sketch projection over `lanes`.
fn project_marker_sketches(
    features: &mut [cadmpeg_ir::features::Feature],
    history: &FeatureHistory,
    lanes: &[FeatureInputLane],
) -> (Vec<crate::design_read::sketches::Sketch>, Vec<SketchEntity>) {
    use crate::resolved_features::profiles::{
        project_marker_backed_sketches, HeldMarkerGeometry, MarkerSketchEntities, MarkerSources,
    };
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &arena,
        &cadmpeg_core::decode::DecodePolicy::service(),
    )
    .expect("fixture fits service policy");
    let mut sketches = Vec::new();
    let mut entities = Vec::new();
    crate::test_support::design_read::on_nodes(features, |read_nodes| {
        project_marker_backed_sketches(
            &ctx,
            read_nodes,
            &mut sketches,
            MarkerSketchEntities {
                projected: &mut entities,
                held: &mut HeldMarkerGeometry::default(),
            },
            MarkerSources {
                histories: std::slice::from_ref(history),
                lanes,
                solid: &crate::resolved_features::stream_readings::SolidEdges::default(),
            },
            &mut Vec::new(),
        )
    })
    .expect("marker projection fits service policy");
    (sketches, entities)
}

fn cylinder(id: usize, x: f64) -> Surface {
    Surface {
        id: SurfaceId::mint(format!("test:model:entity#surface-{id}")).expect("identity grammar"),
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
            cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
                Point3::new(x, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                2.0,
            )
            .unwrap(),
        )),
        source_object: None,
    }
}

fn profile_line(sketch: &SketchId, ordinal: usize, start: Point2, end: Point2) -> SketchEntity {
    SketchEntity::new(
        SketchEntityId::mint(format!("synthetic:test:id#profile-line-{ordinal}")).unwrap(),
        sketch.clone(),
        SketchGeometry::try_from(SketchGeometryDefinition::Line { start, end }).unwrap(),
    )
}

mod admission;
mod axial_profile;
mod dependencies;
mod feature_ranges;
mod hole_axis;
mod position;
mod writer;
