use super::super::{
    native_dimensioned_circle_construction_state, radial_circle_records, MarkerCircleInputs,
};
use crate::classification::FeatureInputRelationFamily;
use crate::design_read::nodes::Role;
use crate::design_read::parameters::{DimensionDisplay, Parameter, ParameterValue};
use crate::design_read::sketches::{SketchEntity, SketchGeometry};
use crate::records::operand_tag::NativeOperandTag;
use crate::records::{
    FeatureInputLane, FeatureInputOperand, FeatureInputOperandKind, FeatureInputRelationInstance,
    SketchInputEntity, SketchInputKind,
};
use crate::resolved_features::{LEGACY_EXTENDED_SKETCH_MARKER, LEGACY_SKETCH_MARKER};
use crate::test_support::design::{front_sketch, point_entity};
use crate::test_support::history::bare_lane;
use crate::test_support::records::feature_node;
use crate::test_support::sketch_records::{marker_payload, put_marker_head};
use cadmpeg_ir::design::ids::{FeatureId, ParameterId, SketchEntityId, SketchId};
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::FiniteVector;
use cadmpeg_ir::scalar::Length;
use std::collections::BTreeMap;

fn radial_record(radial_index: u16) -> Vec<u8> {
    let mut record = marker_payload(LEGACY_EXTENDED_SKETCH_MARKER, 112);
    record[17..21].copy_from_slice(&2u32.to_le_bytes());
    record[23..31].copy_from_slice(&[0x04, 0x00, 0x02, 0x00, 0x01, 0x00, 0x01, 0x00]);
    record[31..39].copy_from_slice(&[0x00, 0x00, 0x80, 0xbf, 0x00, 0x00, 0x04, 0x00]);
    record[48..56].copy_from_slice(&1.0f64.to_le_bytes());
    record[56..58].copy_from_slice(&radial_index.to_le_bytes());
    record[58..60].copy_from_slice(&radial_index.to_le_bytes());
    record[60..64].copy_from_slice(&1u32.to_le_bytes());
    record[64..72].copy_from_slice(&(-1.0f64).to_le_bytes());
    record[72..76].copy_from_slice(&(-1i32).to_le_bytes());
    for at in (78..94).step_by(4) {
        record[at..at + 4].copy_from_slice(&(-2i32).to_le_bytes());
    }
    record
}

#[test]
fn marker_circle_inputs_match_the_parameter_and_lane_scans() {
    let mut state = 0x2545_f491_u64;
    let mut next = |bound: u64| {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        u32::try_from((state >> 33) % bound).unwrap()
    };
    let features = ["feature-0", "feature-1", "feature-2", "feature-3"];
    let feature_ids =
        features.map(|feature| FeatureId::mint(format!("synthetic:test:id#{feature}")).unwrap());
    let mut constructions = 0;
    for _ in 0..32 {
        let lanes = (0..4)
            .map(|position| {
                let id = format!("lane-{}", position % 3);
                let mut payload = Vec::new();
                for _ in 0..next(4) {
                    payload.extend(radial_record(u16::try_from(1 + next(5)).unwrap()));
                }
                payload.extend([0; 16]);
                let sketch_entities = (0..next(12))
                    .map(|ordinal| {
                        let offset = u64::from(next(64));
                        let kind = [SketchInputKind::Point, SketchInputKind::LineOrCircle]
                            [usize::try_from(next(2)).unwrap()];
                        let mut marker = SketchInputEntity::new(
                            format!("marker-{}", next(10)),
                            id.clone(),
                            ordinal,
                            offset,
                            kind,
                        );
                        marker.feature_ref = (next(5) != 0)
                            .then(|| features[usize::try_from(next(3)).unwrap()].to_owned());
                        let [u, v] = [next(4), next(4)].map(|grid| f64::from(grid) * 0.001);
                        marker.coordinates_m =
                            (next(6) != 0).then(|| FiniteVector::new([u, v])).flatten();
                        marker
                    })
                    .collect();
                let relation_instances = (0..next(4))
                    .map(|ordinal| FeatureInputRelationInstance {
                        id: format!("relation-{position}-{ordinal}"),
                        parent: id.clone(),
                        ordinal,
                        offset: 0,
                        family: if next(3) == 0 {
                            FeatureInputRelationFamily::PointPointDistance
                        } else {
                            FeatureInputRelationFamily::CircleDiameter
                        },
                        class_ref: "class".into(),
                        feature_ref: features[usize::try_from(next(4)).unwrap()].into(),
                        scalars: crate::records::relation_scalars::RelationScalars::from_refs(
                            vec!["scalar".into()],
                            None,
                            None,
                        )
                        .unwrap(),
                        operands: vec![FeatureInputOperand {
                            offset: 0,
                            reference_ref: "reference".into(),
                            kind: FeatureInputOperandKind::Native(
                                NativeOperandTag::try_from(0x829a).unwrap(),
                            ),
                            entity_index: 0,
                            entity_ref: Some(format!("marker-{}", next(10))),
                        }],
                    })
                    .collect();
                FeatureInputLane {
                    id,
                    configuration: None,
                    native_payload: payload.into(),
                    classes: Vec::new(),
                    names: Vec::new(),
                    scalars: Vec::new(),
                    relation_bindings: Vec::new(),
                    relation_instances,
                    body_selections: Vec::new(),
                    edge_selections: Vec::new(),
                    surface_selections: Vec::new(),
                    generated_surface_identities: Vec::new(),
                    references: Vec::new(),
                    sketch_entities,
                }
            })
            .collect::<Vec<_>>();
        let parameters = (0..12)
            .map(|ordinal| Parameter {
                id: ParameterId::mint(format!("synthetic:test:id#parameter-{ordinal}")).unwrap(),
                owner: (next(5) != 0)
                    .then(|| feature_ids[usize::try_from(next(4)).unwrap()].clone()),
                ordinal,
                name: "radial".into(),
                expression: String::new(),
                display: [
                    None,
                    Some(DimensionDisplay::Radius),
                    Some(DimensionDisplay::Diameter),
                ][usize::try_from(next(3)).unwrap()],
                value: Some(ParameterValue::Length(
                    Length::new(f64::from(next(5)) - 1.0).unwrap(),
                )),
                dependencies: Vec::new(),
                properties: BTreeMap::new(),
                pmi: None,
                native_ref: None,
            })
            .collect::<Vec<_>>();
        let inputs = MarkerCircleInputs::new(&parameters, &lanes);

        for id in &feature_ids {
            let expected = parameters
                .iter()
                .filter(|parameter| parameter.owner.as_ref() == Some(id))
                .filter_map(|parameter| {
                    parameter.radius().map(|radius| (parameter.ordinal, radius))
                })
                .collect::<Vec<_>>();
            let indexed = inputs
                .radial_dimensions(id)
                .iter()
                .map(|(parameter, radius)| (parameter.ordinal, *radius))
                .collect::<Vec<_>>();
            assert_eq!(indexed, expected);
        }
        for lane in &lanes {
            let last = lanes.iter().rfind(|other| other.id == lane.id).unwrap();
            assert_eq!(
                inputs.lane_radial_records(&lane.id),
                radial_circle_records(&last.native_payload)
            );
        }
        for feature in features {
            let owned =
                |marker: &&SketchInputEntity| marker.feature_ref.as_deref() == Some(feature);
            let expected = lanes
                .iter()
                .enumerate()
                .filter(|(_, lane)| lane.sketch_entities.iter().any(|marker| owned(&marker)))
                .map(|(position, lane)| {
                    let markers = lane.sketch_entities.iter().filter(owned);
                    (
                        position,
                        markers.map(std::ptr::from_ref).collect::<Vec<_>>(),
                    )
                })
                .collect::<Vec<_>>();
            let groups = inputs.markers(feature);
            assert!(groups
                .iter()
                .all(|group| std::ptr::eq(group.lane, &raw const lanes[group.position])));
            let indexed = groups
                .iter()
                .map(|group| {
                    let markers = group
                        .markers
                        .iter()
                        .map(|marker| std::ptr::from_ref(*marker));
                    (group.position, markers.collect::<Vec<_>>())
                })
                .collect::<Vec<_>>();
            assert_eq!(indexed, expected);

            let expected = lanes
                .iter()
                .flat_map(|lane| &lane.relation_instances)
                .filter(|relation| {
                    relation.feature_ref == feature
                        && relation.family == FeatureInputRelationFamily::CircleDiameter
                })
                .map(std::ptr::from_ref)
                .collect::<Vec<_>>();
            let indexed = inputs
                .circle_diameters(feature)
                .iter()
                .map(|relation| std::ptr::from_ref(*relation))
                .collect::<Vec<_>>();
            assert_eq!(indexed, expected);

            let markers = lanes
                .iter()
                .flat_map(|lane| &lane.sketch_entities)
                .filter(owned)
                .collect::<Vec<_>>();
            for center in &markers {
                let Some([cu, cv]) = center.coordinates_m.map(FiniteVector::get) else {
                    continue;
                };
                for radial in &markers {
                    let Some([ru, rv]) = radial.coordinates_m.map(FiniteVector::get) else {
                        continue;
                    };
                    let radius = (ru - cu).hypot(rv - cv) * 1000.0;
                    let expected = native_dimensioned_circle_construction_state(
                        &lanes, feature, center, radius,
                    );
                    constructions += usize::from(expected.is_some());
                    assert_eq!(inputs.construction_state(feature, center, radius), expected);
                }
            }
        }
    }
    assert!(constructions > 0);
}

const FEATURE: &str = "sldprt:history:feature#1";
const RECORD_AT: usize = 0;

fn construction_record(radial_index: u16) -> Vec<u8> {
    let mut record = marker_payload(LEGACY_SKETCH_MARKER, 121);
    record[5..13].copy_from_slice(&[0xff, 0xff, 0xff, 0xff, 0x04, 0x00, 0xff, 0xff]);
    record[17..21].copy_from_slice(&7u32.to_le_bytes());
    record[23..31].copy_from_slice(&[0x04, 0x00, 0x02, 0x00, 0x02, 0x00, 0x00, 0x00]);
    record[31..39].copy_from_slice(&[0x00, 0x00, 0x80, 0xbf, 0x00, 0x00, 0x0c, 0x00]);
    record[48..56].copy_from_slice(&1.0f64.to_le_bytes());
    record[56..58].copy_from_slice(&radial_index.to_le_bytes());
    record[58..60].copy_from_slice(&radial_index.to_le_bytes());
    record[64..72].copy_from_slice(&(-1.0f64).to_le_bytes());
    record[72..76].copy_from_slice(&1i32.to_le_bytes());
    record[76..78].copy_from_slice(&8u16.to_le_bytes());
    for at in (78..94).step_by(4) {
        record[at..at + 4].copy_from_slice(&(-2i32).to_le_bytes());
    }
    put_marker_head(&mut record, 104, LEGACY_SKETCH_MARKER);
    record
}

/// A sketch feature with a center at (1 mm, 2 mm), a point 3 mm from it and a radius of 3 mm.
fn dimensioned_circle(record: Vec<u8>) -> (FeatureInputLane, Parameter, Vec<SketchEntity>) {
    let lane_id = "sldprt:feature-input:resolved-features#0";
    let sketch = SketchId::mint("synthetic:test:id#sketch").unwrap();
    let marker = |id: &str, offset, kind, point| {
        let mut marker = SketchInputEntity::new(id.to_owned(), lane_id.to_owned(), 0, offset, kind);
        marker.feature_ref = Some(FEATURE.into());
        marker.coordinates_m = FiniteVector::new(point);
        marker
    };
    let mut native_payload = record;
    native_payload.extend([0; 200]);
    let lane = FeatureInputLane {
        native_payload: native_payload.into(),
        sketch_entities: vec![
            marker("center", 0, SketchInputKind::LineOrCircle, [0.001, 0.002]),
            marker("rim", 210, SketchInputKind::Point, [0.004, 0.002]),
        ],
        ..bare_lane(lane_id)
    };
    let parameter = Parameter {
        id: ParameterId::mint("synthetic:test:id#radius").unwrap(),
        owner: Some(FeatureId::mint("synthetic:test:id#feature").unwrap()),
        ordinal: 0,
        name: "radial".into(),
        expression: String::new(),
        display: Some(DimensionDisplay::Radius),
        value: Some(ParameterValue::Length(Length::new(3.0).unwrap())),
        dependencies: Vec::new(),
        properties: BTreeMap::new(),
        pmi: None,
        native_ref: None,
    };
    let rim = point_entity("synthetic:test:id#rim", &sketch, Point2::new(4.0, 2.0))
        .with_native_ref(Some("rim".into()));
    let center = point_entity("synthetic:test:id#center", &sketch, Point2::new(1.0, 2.0))
        .with_native_ref(Some("center".into()));
    (lane, parameter, vec![rim, center])
}

fn project(
    lane: FeatureInputLane,
    parameter: Parameter,
    entities: &mut Vec<SketchEntity>,
    sketches: &mut [crate::design_read::sketches::Sketch],
) {
    let node = feature_node(
        FeatureId::mint("synthetic:test:id#feature").unwrap(),
        None,
        FEATURE,
        Role::Sketch(Some(SketchId::mint("synthetic:test:id#sketch").unwrap())),
    );
    let lanes = [lane];
    super::super::project_marker_dimensioned_circles(
        entities,
        sketches,
        &[node],
        &[parameter],
        &lanes,
    )
    .unwrap();
}

#[test]
fn a_construction_circle_is_no_profile() {
    let (lane, parameter, mut entities) = dimensioned_circle(construction_record(1));
    let mut sketches = [front_sketch(
        SketchId::mint("synthetic:test:id#sketch").unwrap(),
    )];
    project(lane, parameter, &mut entities, &mut sketches);
    assert_eq!(entities.len(), 3);
    assert!(entities[2].construction);
    assert_eq!(sketches[0].profiles.len(), 0);
}

#[test]
fn two_streams_that_agree_on_a_dimensioned_circle_draw_it_once() {
    let (first, parameter, mut entities) = dimensioned_circle(construction_record(1));
    let mut second = first.clone();
    second.id = "sldprt:feature-input:resolved-features#1".into();
    for marker in &mut second.sketch_entities {
        let id = format!("{}-again", marker.id());
        *marker = SketchInputEntity {
            feature_ref: marker.feature_ref.clone(),
            coordinates_m: marker.coordinates_m,
            ..SketchInputEntity::new(id, second.id.clone(), 0, marker.offset(), marker.kind())
        };
    }
    let mut sketches = [front_sketch(
        SketchId::mint("synthetic:test:id#sketch").unwrap(),
    )];
    let node = feature_node(
        FeatureId::mint("synthetic:test:id#feature").unwrap(),
        None,
        FEATURE,
        Role::Sketch(Some(SketchId::mint("synthetic:test:id#sketch").unwrap())),
    );
    super::super::project_marker_dimensioned_circles(
        &mut entities,
        &mut sketches,
        &[node],
        &[parameter],
        &[first, second],
    )
    .unwrap();
    assert_eq!(entities.len(), 3);
}

#[test]
fn the_sketch_frame_places_a_dimensioned_circle_that_no_fit_places() {
    let (lane, parameter, _) = dimensioned_circle(construction_record(1));
    let mut entities = Vec::new();
    let mut sketches = [front_sketch(
        SketchId::mint("synthetic:test:id#sketch").unwrap(),
    )];
    project(lane, parameter, &mut entities, &mut sketches);
    assert_eq!(entities.len(), 1);
}

#[test]
fn a_circle_that_the_fit_places_against_the_sketch_frame_is_charged() {
    let (lane, parameter, _) = dimensioned_circle(construction_record(1));
    let sketch = SketchId::mint("synthetic:test:id#sketch").unwrap();
    let mut entities = [("center", 2.0, 1.0), ("rim", 2.0, 4.0)]
        .map(|(marker, u, v)| {
            let id = format!("synthetic:test:id#{marker}");
            point_entity(id, &sketch, Point2::new(u, v)).with_native_ref(Some(marker.into()))
        })
        .to_vec();
    let node = feature_node(
        FeatureId::mint("synthetic:test:id#feature").unwrap(),
        None,
        FEATURE,
        Role::Sketch(Some(sketch.clone())),
    );
    let notes = super::super::project_marker_dimensioned_circles(
        &mut entities,
        &mut [front_sketch(sketch)],
        &[node],
        &[parameter],
        &[lane],
    )
    .unwrap();
    assert_eq!(entities.len(), 3);
    let codes = notes.into_notes().map(|note| note.code).collect::<Vec<_>>();
    assert_eq!(
        codes,
        [crate::loss::SldprtLossCode::SketchRelationPointPlaceUnsettled.kind()]
    );
}

#[test]
fn a_native_carrier_stays_where_no_sketch_takes_its_circle() {
    let (lane, parameter, mut entities) = dimensioned_circle(radial_record(1));
    let carrier = SketchEntity::new(
        SketchEntityId::mint("synthetic:test:id#carrier").unwrap(),
        SketchId::mint("synthetic:test:id#sketch").unwrap(),
        SketchGeometry::native(
            cadmpeg_core::text::NonBlankString::new("native-circle").expect("nonempty"),
        ),
    )
    .with_native_ref(Some(format!(
        "sldprt:feature-input:sketch-entity#0:{RECORD_AT}"
    )));
    entities.push(carrier.clone());
    project(lane, parameter, &mut entities, &mut []);
    assert!(entities.contains(&carrier));
}

fn unframed_sketch(id: SketchId) -> crate::design_read::sketches::Sketch {
    crate::design_read::sketches::Sketch {
        placement: crate::design_read::sketches::SketchPlacement::Unresolved {},
        ..front_sketch(id)
    }
}

/// The codes charged where the marker circles of `sketch` are projected onto
/// `entities`.
fn circle_codes(
    sketch: crate::design_read::sketches::Sketch,
    entities: &mut Vec<SketchEntity>,
) -> Vec<cadmpeg_ir::report::loss::LossKind> {
    let (lane, parameter, _) = dimensioned_circle(construction_record(1));
    let node = feature_node(
        FeatureId::mint("synthetic:test:id#feature").unwrap(),
        None,
        FEATURE,
        Role::Sketch(Some(sketch.id.clone())),
    );
    let notes = super::super::project_marker_dimensioned_circles(
        entities,
        &mut [sketch],
        &[node],
        &[parameter],
        &[lane],
    )
    .unwrap();
    notes.into_notes().map(|note| note.code).collect()
}

/// Points that the fit of the markers reads with the two axes exchanged.
fn exchanged_points(sketch: &SketchId) -> Vec<SketchEntity> {
    [("center", 2.0, 1.0), ("rim", 2.0, 4.0)]
        .map(|(marker, u, v)| {
            let id = format!("synthetic:test:id#{marker}");
            point_entity(id, sketch, Point2::new(u, v)).with_native_ref(Some(marker.into()))
        })
        .to_vec()
}

#[test]
fn a_sketch_without_a_frame_contradicts_no_fitted_circle() {
    let sketch = SketchId::mint("synthetic:test:id#sketch").unwrap();
    let mut entities = exchanged_points(&sketch);
    let codes = circle_codes(unframed_sketch(sketch), &mut entities);
    assert_eq!(entities.len(), 3);
    assert_eq!(codes, []);
}

#[test]
fn a_circle_of_a_sketch_without_a_frame_says_that_its_place_is_assumed() {
    let sketch = SketchId::mint("synthetic:test:id#sketch").unwrap();
    let mut entities = Vec::new();
    let codes = circle_codes(unframed_sketch(sketch), &mut entities);
    assert_eq!(entities.len(), 1);
    assert_eq!(
        codes,
        [crate::loss::SldprtLossCode::SketchRelationPointPlaceUnsettled.kind()]
    );
}

#[test]
fn a_fitted_dimension_relation_circle_against_the_sketch_frame_is_charged() {
    let (mut lane, mut parameter, _) = dimensioned_circle(construction_record(1));
    parameter.native_ref = Some("scalar".into());
    lane.relation_instances = vec![FeatureInputRelationInstance {
        id: "relation".into(),
        parent: lane.id.clone(),
        ordinal: 0,
        offset: 0,
        family: FeatureInputRelationFamily::CircleDiameter,
        class_ref: "class".into(),
        feature_ref: FEATURE.into(),
        scalars: crate::records::relation_scalars::RelationScalars::from_refs(
            vec!["scalar".into()],
            None,
            None,
        )
        .unwrap(),
        operands: vec![FeatureInputOperand {
            offset: 0,
            reference_ref: "reference".into(),
            kind: FeatureInputOperandKind::Native(NativeOperandTag::try_from(0x829a).unwrap()),
            entity_index: 0,
            entity_ref: Some("center".into()),
        }],
    }];
    let sketch = SketchId::mint("synthetic:test:id#sketch").unwrap();
    let mut entities = exchanged_points(&sketch);
    let node = feature_node(
        FeatureId::mint("synthetic:test:id#feature").unwrap(),
        None,
        FEATURE,
        Role::Sketch(Some(sketch.clone())),
    );
    let notes = super::super::project_dimensioned_sketch_geometry(
        &mut entities,
        &[front_sketch(sketch)],
        &[],
        &[node],
        &[parameter],
        &[lane],
    )
    .unwrap();
    assert_eq!(entities.len(), 3);
    let codes = notes.into_notes().map(|note| note.code).collect::<Vec<_>>();
    assert_eq!(
        codes,
        [crate::loss::SldprtLossCode::SketchRelationPointPlaceUnsettled.kind()]
    );
}
