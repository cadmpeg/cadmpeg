//! Spatial-point marker and geometry-layout tests.

use crate::design_read::nodes::Role;
use crate::records::operand_tag::NativeOperandTag;
use crate::records::FeatureSource;
use crate::records::{
    Feature as NativeFeature, FeatureInputClass, FeatureInputLane, FeatureInputName,
    FeatureInputOperand, FeatureInputOperandKind, FeatureInputScalar, FeatureInputScalarRole,
    ObjectId,
};
use crate::resolved_features::markers::reference_cells;
use crate::resolved_features::markers::relation_bindings;
use crate::resolved_features::markers::spatial_sketches;
use crate::test_support::history::history;
use crate::test_support::records::{
    feature_lane, feature_node, history_feature, input_class, input_name,
};
use cadmpeg_ir::design::ids::FeatureId;

fn bare_operand(kind: FeatureInputOperandKind, entity_index: u16) -> FeatureInputOperand {
    FeatureInputOperand {
        offset: 0,
        reference_ref: String::new(),
        kind,
        entity_index,
        entity_ref: None,
    }
}

fn binding_scalar(
    feature: &str,
    offset: u64,
    operands: Vec<FeatureInputOperand>,
) -> FeatureInputScalar {
    FeatureInputScalar {
        id: "scalar".into(),
        parent: "lane".into(),
        feature_ref: Some(feature.into()),
        ordinal: 0,
        offset,
        object_id: Some(1),
        name: "name".into(),
        value: Some(cadmpeg_ir::scalar::FiniteReal::new(1.0).expect("finite test scalar")),
        role: FeatureInputScalarRole::Driving,
        operands,
        archive_class: None,
        archive_object_id: None,
    }
}

#[test]
fn reference_cells_bind_reused_lane_local_tokens_to_their_declared_class() {
    let parent = "sldprt:feature-input:resolved-features#synthetic";
    let kind = FeatureInputOperandKind::Native(NativeOperandTag::try_from(0x81d5).unwrap());
    let reference = |offset| FeatureInputOperand {
        offset,
        reference_ref: format!("sldprt:feature-input:reference#synthetic:{offset}"),
        kind,
        entity_index: 0,
        entity_ref: None,
    };
    let scalars = [FeatureInputScalar {
        id: "scalar".into(),
        parent: parent.into(),
        feature_ref: None,
        ordinal: 0,
        offset: 100,
        object_id: Some(1),
        name: "name".into(),
        value: Some(cadmpeg_ir::scalar::FiniteReal::new(1.0).expect("finite test scalar")),
        role: FeatureInputScalarRole::Driving,
        operands: vec![reference(143), reference(287)],
        archive_class: None,
        archive_object_id: None,
    }];
    let classes = [FeatureInputClass {
        id: "sldprt:feature-input:class#synthetic:155".into(),
        parent: parent.into(),
        ordinal: 0,
        offset: 155,
        name: "sgEntHandle".into(),
    }];

    let references = reference_cells(&scalars, &classes).unwrap();

    assert_eq!(references.len(), 2);
    assert!(references
        .iter()
        .all(|reference| { reference.class_ref.as_deref() == Some(classes[0].id.as_str()) }));

    let mut ambiguous_classes = classes.to_vec();
    ambiguous_classes.push(FeatureInputClass {
        id: "sldprt:feature-input:class#synthetic:299".into(),
        parent: parent.into(),
        ordinal: 1,
        offset: 299,
        name: "sgArcHandle".into(),
    });
    assert!(reference_cells(&scalars, &ambiguous_classes)
        .unwrap()
        .iter()
        .all(|reference| reference.class_ref.is_none()));
}

#[test]
fn relation_binding_requires_family_operand_signature() {
    let class = input_class("class", "lane", 10, "sgLLDist");
    let scalar = |kind| {
        binding_scalar(
            "sketch",
            20,
            vec![bare_operand(kind, 0), bare_operand(kind, 1)],
        )
    };

    assert_eq!(
        relation_bindings(
            "lane",
            std::slice::from_ref(&class),
            &[scalar(FeatureInputOperandKind::E1)],
            &[],
        )
        .unwrap()
        .len(),
        1
    );
    assert!(relation_bindings(
        "lane",
        &[class],
        &[scalar(FeatureInputOperandKind::Native(
            NativeOperandTag::TAG_8DDA
        ))],
        &[],
    )
    .unwrap()
    .is_empty());
}

#[test]
fn relation_binding_with_ambiguous_declarations_is_withheld() {
    let class =
        |offset: u64, name: &str| input_class(&format!("class-{offset}"), "lane", offset, name);
    let scalar = binding_scalar(
        "sketch",
        30,
        vec![
            bare_operand(
                FeatureInputOperandKind::Native(NativeOperandTag::TAG_8152),
                0,
            ),
            bare_operand(
                FeatureInputOperandKind::Native(NativeOperandTag::TAG_8152),
                1,
            ),
        ],
    );

    assert!(relation_bindings(
        "lane",
        &[class(10, "sgPntPntDist"), class(20, "sgPntPntVertDist")],
        &[scalar],
        &[],
    )
    .unwrap()
    .is_empty());
}

#[test]
fn scoped_relation_binding_does_not_cross_feature_interval() {
    let class = input_class("class", "lane", 10, "sgPntPntDist");
    let scalar = binding_scalar(
        "second",
        120,
        vec![
            bare_operand(
                FeatureInputOperandKind::Native(NativeOperandTag::TAG_8152),
                0,
            ),
            bare_operand(
                FeatureInputOperandKind::Native(NativeOperandTag::TAG_8152),
                1,
            ),
        ],
    );

    assert!(relation_bindings(
        "lane",
        &[class],
        &[scalar],
        &[(0, Some(100), "first".into()), (100, None, "second".into())]
    )
    .unwrap()
    .is_empty());
}

#[test]
fn spatial_lines_that_the_configurations_agree_on_are_one_sketch() {
    let lane = |number: usize, end: f64| {
        let mut payload = vec![0; 40];
        for point in [[0.0, 0.0, 0.0], [end, 2.0, 3.0]] {
            payload.extend([0xff, 0xfe, 0xff, 0x06]);
            payload.extend("Vertex".encode_utf16().flat_map(u16::to_le_bytes));
            payload.extend([0x00; 27]);
            payload.extend([0x0e, 0x00]);
            payload.extend(point.map(f64::to_le_bytes).concat());
        }
        let id = format!("lane#{number}");
        FeatureInputLane {
            configuration: Some(number.to_string()),
            names: vec![FeatureInputName {
                object_id: ObjectId::from_value(1),
                ..input_name("name", &id, 0, "3D Sketch")
            }],
            ..feature_lane(&id, payload)
        }
    };
    let read = |ends: &[f64]| {
        let history = history(vec![NativeFeature {
            source_id: FeatureSource::from_value(1),
            ..history_feature(
                "sketch",
                "3D Sketch",
                "3DSketch",
                Some("mo3DProfileFeature_c"),
            )
        }]);
        let mut nodes = vec![feature_node(
            FeatureId::mint("sldprt:model:feature#1".to_owned()).expect("identity grammar"),
            Some("3D Sketch"),
            "sketch",
            Role::SpatialSketch(None),
        )];
        let lanes = ends
            .iter()
            .enumerate()
            .map(|(number, end)| lane(number, *end));
        let mut losses = Vec::new();
        let (sketches, entities) = spatial_sketches(
            &mut nodes,
            &[history],
            &lanes.collect::<Vec<_>>(),
            None,
            &mut losses,
        );
        let configurations = sketches.into_iter().map(|sketch| sketch.configuration);
        (configurations.collect::<Vec<_>>(), entities.len(), losses)
    };
    let (single, single_len, single_losses) = read(&[1.0]);
    assert_eq!((single, single_len), (vec![Some("0".to_owned())], 1));
    assert!(single_losses.is_empty());
    let (agree, agree_len, agree_losses) = read(&[1.0, 1.0]);
    assert_eq!((agree, agree_len), (vec![None], 1));
    assert!(agree_losses.is_empty());
    let (near, near_len, near_losses) = read(&[1.0, 1.0 + 1.0e-12]);
    assert_eq!((near, near_len), (vec![None], 1));
    assert!(near_losses.is_empty());
    let (disagree, disagree_len, disagree_losses) = read(&[1.0, 1.5]);
    assert_eq!((disagree, disagree_len), (vec![], 0));
    assert_eq!(disagree_losses.len(), 1);
    assert_eq!(
        disagree_losses[0].code,
        crate::loss::SldprtLossCode::SketchSpatialLaneDisagreement.kind()
    );
}

#[test]
fn spatial_vertex_coordinates_scales_metres_to_millimetres() {
    let mut payload = vec![0; 4];
    payload.extend([0xff, 0xfe, 0xff, 0x06]);
    payload.extend("Vertex".encode_utf16().flat_map(u16::to_le_bytes));
    payload.extend([0x00; 27]);
    payload.extend([0x0e, 0x00]);
    payload.extend([1.0_f64, 2.5, -0.25].map(f64::to_le_bytes).concat());
    let points = crate::resolved_features::markers::spatial_vertex_coordinates(&payload);
    assert_eq!(points.len(), 1);
    let point = points[0].get();
    assert_eq!([point.x, point.y, point.z], [1000.0, 2500.0, -250.0]);
}

fn spatial_point_bytes(point: [f64; 3]) -> Vec<u8> {
    let mut payload = vec![0_u8; 74];
    payload[0..5].copy_from_slice(&[0xff, 0xff, 0x07, 0x00, 0x01]);
    payload[5..13].copy_from_slice(&[0xff; 8]);
    payload[13..17].copy_from_slice(&0_u32.to_le_bytes()); // native code 0
    payload[19..23].copy_from_slice(&[0x04, 0x00, 0x02, 0x00]); // Locus::Profile
    payload[23..25].copy_from_slice(&1_u16.to_le_bytes()); // role 1
    payload[29] = 0x04;
    payload[40..48].copy_from_slice(&1.0_f64.to_le_bytes());
    payload[48..50].copy_from_slice(&[0x0e, 0x00]);
    payload[50..74].copy_from_slice(&point.map(f64::to_le_bytes).concat());
    payload
}

#[test]
fn spatial_sketches_falls_through_to_vertex_lines_when_points_disagree() {
    use crate::records::SketchInputEntity;

    let lane = |number: usize, pt_x: f64| {
        let mut payload = spatial_point_bytes([pt_x, 0.0, 0.0]);
        for point in [[0.0, 0.0, 0.0], [1.0, 2.0, 3.0]] {
            payload.extend([0xff, 0xfe, 0xff, 0x06]);
            payload.extend("Vertex".encode_utf16().flat_map(u16::to_le_bytes));
            payload.extend([0x00; 27]);
            payload.extend([0x0e, 0x00]);
            payload.extend(point.map(f64::to_le_bytes).concat());
        }
        let id = format!("lane#{number}");
        let mut marker = SketchInputEntity::new(
            format!("pt#{number}"),
            id.clone(),
            0,
            0,
            crate::records::SketchInputKind::Point,
        )
        .with_test_identity(Some(1), None);
        marker.feature_ref = Some("sketch".into());
        FeatureInputLane {
            configuration: Some(number.to_string()),
            names: vec![FeatureInputName {
                object_id: ObjectId::from_value(1),
                ..input_name("name", &id, 0, "3D Sketch")
            }],
            sketch_entities: vec![marker],
            ..feature_lane(&id, payload)
        }
    };
    let history = history(vec![NativeFeature {
        source_id: FeatureSource::from_value(1),
        ..history_feature(
            "sketch",
            "3D Sketch",
            "3DSketch",
            Some("mo3DProfileFeature_c"),
        )
    }]);
    let mut nodes = vec![feature_node(
        FeatureId::mint("sldprt:model:feature#1".to_owned()).expect("identity grammar"),
        Some("3D Sketch"),
        "sketch",
        Role::SpatialSketch(None),
    )];
    let mut losses = Vec::new();
    let (sketches, entities) = spatial_sketches(
        &mut nodes,
        &[history],
        &[lane(0, 1.0), lane(1, 2.0)],
        None,
        &mut losses,
    );
    // Point disagreement charges a loss and falls through to the agreeing vertex line.
    assert_eq!(sketches.len(), 1);
    assert_eq!(entities.len(), 1);
    assert!(losses.iter().any(|loss| {
        loss.code == crate::loss::SldprtLossCode::SketchSpatialLaneDisagreement.kind()
    }));
}

#[test]
fn spatial_sketches_charges_loss_on_disagreeing_vertex_lines() {
    use crate::records::SketchInputEntity;

    let lane = |number: usize, end_x: f64| {
        let mut payload = spatial_point_bytes([1.0, 0.0, 0.0]);
        for point in [[0.0, 0.0, 0.0], [end_x, 2.0, 3.0]] {
            payload.extend([0xff, 0xfe, 0xff, 0x06]);
            payload.extend("Vertex".encode_utf16().flat_map(u16::to_le_bytes));
            payload.extend([0x00; 27]);
            payload.extend([0x0e, 0x00]);
            payload.extend(point.map(f64::to_le_bytes).concat());
        }
        let id = format!("lane#{number}");
        let mut marker = SketchInputEntity::new(
            format!("pt#{number}"),
            id.clone(),
            0,
            0,
            crate::records::SketchInputKind::Point,
        )
        .with_test_identity(Some(1), None);
        marker.feature_ref = Some("sketch".into());
        FeatureInputLane {
            configuration: Some(number.to_string()),
            names: vec![FeatureInputName {
                object_id: ObjectId::from_value(1),
                ..input_name("name", &id, 0, "3D Sketch")
            }],
            sketch_entities: vec![marker],
            ..feature_lane(&id, payload)
        }
    };
    let history = history(vec![NativeFeature {
        source_id: FeatureSource::from_value(1),
        ..history_feature(
            "sketch",
            "3D Sketch",
            "3DSketch",
            Some("mo3DProfileFeature_c"),
        )
    }]);
    let read = |end_x: f64| {
        let mut nodes = vec![feature_node(
            FeatureId::mint("sldprt:model:feature#1".to_owned()).expect("identity grammar"),
            Some("3D Sketch"),
            "sketch",
            Role::SpatialSketch(None),
        )];
        let mut losses = Vec::new();
        let (sketches, entities) = spatial_sketches(
            &mut nodes,
            std::slice::from_ref(&history),
            &[lane(0, 1.0), lane(1, end_x)],
            None,
            &mut losses,
        );
        let codes = losses
            .iter()
            .map(|loss| loss.code.clone())
            .collect::<Vec<_>>();
        (sketches.len(), entities.len(), codes)
    };
    // A difference in the last digit keeps the point and the vertex line.
    assert_eq!(read(1.0 + 1.0e-12), (1, 2, vec![]));
    // Agreeing point kept, disagreeing vertex lines omitted with loss.
    assert_eq!(
        read(2.0),
        (
            1,
            1,
            vec![crate::loss::SldprtLossCode::SketchSpatialLaneDisagreement.kind()]
        )
    );
}

#[test]
fn reference_cells_index_classes_by_parent_and_offset() {
    const CELLS: u64 = 1 << 14;
    let parent = "sldprt:feature-input:resolved-features#synthetic";
    let kind = FeatureInputOperandKind::Native(NativeOperandTag::try_from(0x81d5).unwrap());
    let cell_offset = |index: u64| 1_000 + index * 32;
    let operands = (0..CELLS)
        .map(|index| FeatureInputOperand {
            offset: cell_offset(index),
            reference_ref: format!("sldprt:feature-input:reference#synthetic:{index}"),
            kind,
            entity_index: 0,
            entity_ref: None,
        })
        .collect();
    let scalars = [FeatureInputScalar {
        id: "scalar".into(),
        parent: parent.into(),
        feature_ref: None,
        ordinal: 0,
        offset: 100,
        object_id: Some(1),
        name: "name".into(),
        value: Some(cadmpeg_ir::scalar::FiniteReal::new(1.0).expect("finite test scalar")),
        role: FeatureInputScalarRole::Driving,
        operands,
        archive_class: None,
        archive_object_id: None,
    }];
    let class = |parent: &str, offset: u64, id: String| FeatureInputClass {
        id,
        parent: parent.into(),
        ordinal: 0,
        offset,
        name: "sgEntHandle".into(),
    };
    let mut classes = (0..CELLS)
        .map(|index| {
            class(
                parent,
                cell_offset(index) + 20,
                format!("undeclared-{index}"),
            )
        })
        .collect::<Vec<_>>();
    classes.push(class(parent, cell_offset(0) + 12, "declared".into()));
    classes.push(class(
        "other-lane",
        cell_offset(1) + 12,
        "other-lane".into(),
    ));

    let references = reference_cells(&scalars, &classes).unwrap();

    assert_eq!(references.len(), usize::try_from(CELLS).unwrap());
    assert!(references
        .iter()
        .all(|reference| reference.class_ref.as_deref() == Some("declared")));
}
