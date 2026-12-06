//! Tests for the `parameters` module.

use super::{
    enrich_history_parameters, native_scalar_matches_discrete_parameter,
    scalar_unit_from_feature_parameter, DeclaredParameters, ScalarOwners, ScalarUnit,
};
use crate::records::FeatureSource;
use crate::records::ObjectId;
use crate::records::{
    FeatureContent, FeatureHistory, FeatureInputClass, FeatureInputLane, FeatureInputName,
    FeatureInputScalar, FeatureInputScalarRole,
};
use std::collections::BTreeMap;

#[test]
fn native_scalar_must_match_an_existing_discrete_parameter() {
    let feature = crate::records::Feature {
        id: "feature".into(),
        parent: "history".into(),
        xml_tag: "Feature".into(),
        tree_parent: None,
        source_id: None,
        ordinal: 0,
        name: "Pattern".into(),
        kind: "Pattern".into(),
        input_class: Some("moLPattern_c".into()),
        suppressed: false,
        parameters: BTreeMap::default(),
        dimension_properties: BTreeMap::default(),
        properties: BTreeMap::default(),
        text: None,
        content: Vec::new(),
    };
    assert!(native_scalar_matches_discrete_parameter(
        &feature, "D1", "15", 15.0
    ));
    assert!(!native_scalar_matches_discrete_parameter(
        &feature,
        "D1",
        "15",
        8.371_160_993_642_741e298
    ));
}

#[test]
fn a_recovered_ambiguous_real_keeps_its_unread_parameter() {
    let feature = crate::records::Feature {
        id: "feature".into(),
        parent: "history".into(),
        xml_tag: "Extrusion".into(),
        tree_parent: None,
        source_id: FeatureSource::from_value(7),
        ordinal: 0,
        name: "Boss".into(),
        kind: "Extrusion".into(),
        input_class: Some("moICE_c".into()),
        suppressed: false,
        parameters: BTreeMap::from([(cadmpeg_core::nonblank_literal!("D1"), "2".into())]),
        dimension_properties: BTreeMap::default(),
        properties: BTreeMap::default(),
        text: None,
        content: Vec::new(),
    };
    let mut histories = vec![FeatureHistory {
        id: "history".into(),
        part_name: None,
        properties: BTreeMap::default(),
        content: Vec::new(),
        configurations: Vec::new(),
        features: vec![feature],
    }];
    let mut payload = vec![0; 180];
    payload[28..30].copy_from_slice(&0x8042_u16.to_le_bytes());
    payload[30..35].copy_from_slice(super::super::NAME_MARKER);
    payload[35] = 2;
    payload[36..40].copy_from_slice(&[b'D', 0, b'7', 0]);
    payload[40..54].copy_from_slice(super::super::VALUE_ONLY_SCALAR_HEADER);
    payload[54..62].copy_from_slice(&0.4_f64.to_le_bytes());
    payload[65..69].copy_from_slice(&9_u32.to_le_bytes());
    payload[98..100].copy_from_slice(&0x8042_u16.to_le_bytes());
    payload[100..105].copy_from_slice(super::super::NAME_MARKER);
    payload[105] = 2;
    payload[106..110].copy_from_slice(&[b'D', 0, b'2', 0]);
    payload[110..124].copy_from_slice(super::super::VALUE_ONLY_SCALAR_HEADER);
    payload[124..132].copy_from_slice(&0.5_f64.to_le_bytes());
    payload[135..139].copy_from_slice(&8_u32.to_le_bytes());
    let mut lane = FeatureInputLane {
        id: "lane".into(),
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
        sketch_entities: Vec::new(),
    };
    lane.names = vec![
        FeatureInputName {
            id: "feature-name".into(),
            parent: "lane".into(),
            ordinal: 0,
            offset: 0,
            object_id: ObjectId::from_value(7),
            value: "Boss".into(),
        },
        FeatureInputName {
            id: "witness-name".into(),
            parent: "lane".into(),
            ordinal: 1,
            offset: 30,
            object_id: None,
            value: "D7".into(),
        },
        FeatureInputName {
            id: "scalar-name".into(),
            parent: "lane".into(),
            ordinal: 2,
            offset: 100,
            object_id: None,
            value: "D2".into(),
        },
    ];
    lane.scalars.push(FeatureInputScalar {
        id: "scalar".into(),
        parent: "lane".into(),
        feature_ref: Some("feature".into()),
        ordinal: 0,
        offset: 124,
        object_id: Some(8),
        name: "scalar-name".into(),
        value: cadmpeg_ir::scalar::FiniteReal::new(0.5),
        role: FeatureInputScalarRole::Native,
        operands: Vec::new(),
        archive_class: None,
        archive_object_id: None,
    });
    enrich_history_parameters(&mut histories, [&lane], true);
    assert_eq!(histories[0].features[0].parameters["D1"], "2");
    assert_eq!(histories[0].features[0].parameters["D2"], "");

    histories[0].features[0].parameters.remove("D2");
    lane.native_payload[0..4].copy_from_slice(&[0xff, 0xff, 1, 0]);
    let relation = "sgPntPntDist";
    let declaration = 94 - 6 - relation.len();
    lane.native_payload[declaration..declaration + 4].copy_from_slice(&[0xff, 0xff, 1, 0]);
    lane.native_payload[declaration + 4..declaration + 6]
        .copy_from_slice(&u16::try_from(relation.len()).unwrap().to_le_bytes());
    lane.native_payload[declaration + 6..94].copy_from_slice(relation.as_bytes());
    lane.classes.push(FeatureInputClass {
        id: "relation".into(),
        parent: "lane".into(),
        ordinal: 0,
        offset: u64::try_from(declaration).unwrap(),
        name: relation.into(),
    });
    enrich_history_parameters(&mut histories, [&lane], true);
    assert!(!histories[0].features[0].parameters.contains_key("D2"));

    let count_relation = "sgLinearPattCntDim";
    let declaration = 94 - 6 - count_relation.len();
    lane.native_payload[declaration..declaration + 4].copy_from_slice(&[0xff, 0xff, 1, 0]);
    lane.native_payload[declaration + 4..declaration + 6]
        .copy_from_slice(&u16::try_from(count_relation.len()).unwrap().to_le_bytes());
    lane.native_payload[declaration + 6..94].copy_from_slice(count_relation.as_bytes());
    lane.classes[0].offset = u64::try_from(declaration).unwrap();
    lane.classes[0].name = count_relation.into();
    enrich_history_parameters(&mut histories, [&lane], true);
    assert!(!histories[0].features[0].parameters.contains_key("D2"));
}

#[test]
fn fillet_dimensions_are_lengths() {
    let feature = crate::records::Feature {
        id: "feature".into(),
        parent: "history".into(),
        xml_tag: "Feature".into(),
        tree_parent: None,
        source_id: None,
        ordinal: 0,
        name: "Fillet".into(),
        kind: "Fillet".into(),
        input_class: Some("Fillet_c".into()),
        suppressed: false,
        parameters: BTreeMap::from([(cadmpeg_core::nonblank_literal!("D1"), "R0".into())]),
        dimension_properties: BTreeMap::default(),
        properties: BTreeMap::default(),
        text: None,
        content: Vec::new(),
    };
    assert_eq!(
        scalar_unit_from_feature_parameter(&feature, "D1"),
        Some(super::ScalarUnit::Length)
    );
    assert_eq!(
        scalar_unit_from_feature_parameter(&feature, "missing"),
        None
    );
    let mut numeric = feature;
    numeric
        .parameters
        .insert(cadmpeg_core::nonblank_literal!("D1"), "0".into());
    assert_eq!(
        scalar_unit_from_feature_parameter(&numeric, "D1"),
        Some(super::ScalarUnit::Length)
    );

    let mut cosmetic_thread = numeric.clone();
    cosmetic_thread.kind = "CosmeticThread".into();
    cosmetic_thread.input_class = Some("moCosmeticThread_c".into());
    cosmetic_thread.parameters = BTreeMap::from([
        (cadmpeg_core::nonblank_literal!("D1"), "12".into()),
        (cadmpeg_core::nonblank_literal!("D2"), "<MOD-DIAM>6".into()),
    ]);
    for name in ["D1", "D2"] {
        assert_eq!(
            scalar_unit_from_feature_parameter(&cosmetic_thread, name),
            Some(super::ScalarUnit::Length),
            "{name}"
        );
    }

    let mut variable = numeric;
    variable.kind = "VarFillet".into();
    variable.input_class = Some("VarFillet_c".into());
    variable
        .parameters
        .insert(cadmpeg_core::nonblank_literal!("D0"), "R0".into());
    variable
        .parameters
        .insert(cadmpeg_core::nonblank_literal!("D01"), "R0".into());
    assert_eq!(
        scalar_unit_from_feature_parameter(&variable, "D0"),
        Some(super::ScalarUnit::Length)
    );
    assert_eq!(
        scalar_unit_from_feature_parameter(&variable, "D01"),
        Some(super::ScalarUnit::Length)
    );
    assert_eq!(
        scalar_unit_from_feature_parameter(&variable, "D1"),
        Some(super::ScalarUnit::Length)
    );
}

#[test]
fn thin_cut_native_dimensions_are_lengths() {
    let feature = crate::records::Feature {
        id: "feature".into(),
        parent: "history".into(),
        xml_tag: "Extrusion".into(),
        tree_parent: None,
        source_id: None,
        ordinal: 0,
        name: "Thin cut".into(),
        kind: "Cut-Extrude-Thin".into(),
        input_class: None,
        suppressed: false,
        parameters: BTreeMap::from([
            (cadmpeg_core::nonblank_literal!("D5"), "0.3".into()),
            (cadmpeg_core::nonblank_literal!("D6"), "0.1".into()),
            (cadmpeg_core::nonblank_literal!("D7"), "0.2".into()),
        ]),
        dimension_properties: BTreeMap::default(),
        properties: BTreeMap::default(),
        text: None,
        content: Vec::new(),
    };

    for name in ["D5", "D6", "D7"] {
        assert_eq!(
            scalar_unit_from_feature_parameter(&feature, name),
            Some(ScalarUnit::Length)
        );
    }
    assert_eq!(scalar_unit_from_feature_parameter(&feature, "D8"), None);
}

fn thin_revolve_lengths(kind: &str, class: &str) {
    let feature = crate::records::Feature {
        id: "feature".into(),
        parent: "history".into(),
        xml_tag: "Feature".into(),
        tree_parent: None,
        source_id: FeatureSource::from_value(1),
        ordinal: 0,
        name: "Thin".into(),
        kind: kind.into(),
        input_class: Some(class.into()),
        suppressed: false,
        parameters: BTreeMap::from([
            (cadmpeg_core::nonblank_literal!("D1"), "60°".into()),
            (cadmpeg_core::nonblank_literal!("D3"), "0".into()),
        ]),
        dimension_properties: BTreeMap::default(),
        properties: BTreeMap::default(),
        text: None,
        content: vec![FeatureContent::Dimension("D3".into())],
    };
    assert_eq!(scalar_unit_from_feature_parameter(&feature, "D2"), None);
    let mut explicit_angle = feature.clone();
    explicit_angle
        .parameters
        .insert(cadmpeg_core::nonblank_literal!("D3"), "90deg".into());
    assert!(!crate::history::parameters::native_parameter_is_length(
        &explicit_angle,
        "D3",
        Some("90deg"),
    ));
    let mut histories = vec![FeatureHistory {
        id: "history".into(),
        part_name: None,
        properties: BTreeMap::default(),
        content: Vec::new(),
        configurations: Vec::new(),
        features: vec![feature],
    }];
    let mut names = vec![FeatureInputName {
        id: "feature-name".into(),
        parent: "lane".into(),
        ordinal: 0,
        offset: 0,
        object_id: ObjectId::from_value(1),
        value: "Thin".into(),
    }];
    let mut scalars = Vec::new();
    let mut bytes = vec![0; 160];
    for (index, (name, value)) in [
        ("D1", std::f64::consts::FRAC_PI_3),
        ("D3", 0.000_000_25_f64),
        ("D4", 0.007_5),
    ]
    .into_iter()
    .enumerate()
    {
        let name_offset = 16 + index * 48;
        let mut record = super::NAME_MARKER.to_vec();
        record.push(2);
        for unit in name.encode_utf16() {
            record.extend_from_slice(&unit.to_le_bytes());
        }
        record.extend_from_slice(super::VALUE_ONLY_SCALAR_HEADER);
        let offset = name_offset + record.len();
        bytes[name_offset..offset].copy_from_slice(&record);
        bytes[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
        let name_id = format!("name-{index}");
        names.push(FeatureInputName {
            id: name_id.clone(),
            parent: "lane".into(),
            ordinal: u32::try_from(index + 1).unwrap(),
            offset: u64::try_from(name_offset).unwrap(),
            object_id: None,
            value: name.into(),
        });
        scalars.push(FeatureInputScalar {
            id: format!("scalar-{index}"),
            parent: "lane".into(),
            feature_ref: Some("feature".into()),
            ordinal: u32::try_from(index).unwrap(),
            offset: u64::try_from(offset).unwrap(),
            object_id: Some(u32::try_from(index + 2).unwrap()),
            name: name_id,
            value: Some(cadmpeg_ir::scalar::FiniteReal::new(value).unwrap()),
            role: FeatureInputScalarRole::Native,
            operands: Vec::new(),
            archive_class: None,
            archive_object_id: None,
        });
    }
    let lane = FeatureInputLane {
        id: "lane".into(),
        configuration: None,
        native_payload: bytes.into(),
        classes: Vec::new(),
        names,
        scalars,
        relation_bindings: Vec::new(),
        relation_instances: Vec::new(),
        body_selections: Vec::new(),
        edge_selections: Vec::new(),
        surface_selections: Vec::new(),
        generated_surface_identities: Vec::new(),
        references: Vec::new(),
        sketch_entities: Vec::new(),
    };
    enrich_history_parameters(&mut histories, [&lane], true);
    let parameters = &histories[0].features[0].parameters;
    for (name, expected) in [("D3", 0.000_25), ("D4", 7.5)] {
        let length =
            crate::history::literals::parse_dimension_length_mm(&parameters[name]).unwrap();
        assert!((length.get() - expected).abs() < 1e-12);
    }
    let angle = crate::history::literals::parse_angle_rad(&parameters["D1"]).unwrap();
    assert!((angle.get() - std::f64::consts::FRAC_PI_3).abs() < 1e-14);
    assert!(parameters["D1"].ends_with("rad"));
    let mut unsupported = histories.clone();
    let feature = &mut unsupported[0].features[0];
    feature.kind = "CustomOperation".into();
    feature.input_class = None;
    feature.parameters = BTreeMap::from([
        (cadmpeg_core::nonblank_literal!("D1"), "60°".into()),
        (cadmpeg_core::nonblank_literal!("D3"), "0".into()),
    ]);
    enrich_history_parameters(&mut unsupported, [&lane], true);
    let parameters = &unsupported[0].features[0].parameters;
    assert_eq!(parameters["D1"], "60°");
    assert_eq!(parameters["D3"], "0");
    assert!(!parameters.contains_key("D4"));
}

#[test]
fn thin_revolve_keeps_small_and_unlisted_wall_lengths() {
    thin_revolve_lengths("Revolve-Thin", "moRevolutionThin_c");
}

#[test]
fn thin_cut_revolve_keeps_small_and_unlisted_wall_lengths() {
    thin_revolve_lengths("Cut-Revolve-Thin", "moRevCutThin_c");
}

#[test]
fn sketch_source_dimension_establishes_scalar_unit() {
    let feature = crate::records::Feature {
        id: "feature".into(),
        parent: "history".into(),
        xml_tag: "Sketch".into(),
        tree_parent: None,
        source_id: None,
        ordinal: 0,
        name: "Sketch".into(),
        kind: "Sketch".into(),
        input_class: Some("moProfileFeature_c".into()),
        suppressed: false,
        parameters: BTreeMap::from([
            (cadmpeg_core::nonblank_literal!("depth"), "0.75".into()),
            (cadmpeg_core::nonblank_literal!("angle"), "90°".into()),
            (cadmpeg_core::nonblank_literal!("unowned"), "1".into()),
        ]),
        dimension_properties: BTreeMap::default(),
        properties: BTreeMap::default(),
        text: None,
        content: vec![
            FeatureContent::Dimension("depth".into()),
            FeatureContent::Dimension("angle".into()),
        ],
    };

    assert_eq!(
        scalar_unit_from_feature_parameter(&feature, "depth"),
        Some(ScalarUnit::Length)
    );
    assert_eq!(
        scalar_unit_from_feature_parameter(&feature, "angle"),
        Some(ScalarUnit::Angle)
    );
    assert_eq!(
        scalar_unit_from_feature_parameter(&feature, "unowned"),
        None
    );
}

#[test]
fn explicit_sketch_dimension_scalar_preserves_display_outside_object_range() {
    let feature = crate::records::Feature {
        id: "feature".into(),
        parent: "history".into(),
        xml_tag: "Sketch".into(),
        tree_parent: None,
        source_id: FeatureSource::from_value(1738),
        ordinal: 0,
        name: "Sketch".into(),
        kind: "Sketch".into(),
        input_class: Some("moProfileFeature_c".into()),
        suppressed: false,
        parameters: BTreeMap::from([(
            cadmpeg_core::nonblank_literal!("D1"),
            "<MOD-DIAM>0.281".into(),
        )]),
        dimension_properties: BTreeMap::default(),
        properties: BTreeMap::default(),
        text: None,
        content: vec![FeatureContent::Dimension("D1".into())],
    };
    let mut later_feature = feature.clone();
    later_feature.id = "later-feature".into();
    later_feature.source_id = FeatureSource::from_value(2000);
    later_feature.name = "Later".into();
    later_feature.parameters.clear();
    let mut histories = vec![FeatureHistory {
        id: "history".into(),
        part_name: None,
        properties: BTreeMap::default(),
        content: Vec::new(),
        configurations: Vec::new(),
        features: vec![feature, later_feature],
    }];
    let lane = FeatureInputLane {
        id: "lane".into(),
        configuration: None,
        native_payload: vec![0; 136].into(),
        classes: Vec::new(),
        names: vec![
            FeatureInputName {
                id: "feature-name".into(),
                parent: "lane".into(),
                ordinal: 0,
                offset: 0,
                object_id: ObjectId::from_value(1738),
                value: "Sketch".into(),
            },
            FeatureInputName {
                id: "later-feature-name".into(),
                parent: "lane".into(),
                ordinal: 1,
                offset: 64,
                object_id: ObjectId::from_value(2000),
                value: "Later".into(),
            },
            FeatureInputName {
                id: "d1-name".into(),
                parent: "lane".into(),
                ordinal: 2,
                offset: 100,
                object_id: None,
                value: "D1".into(),
            },
        ],
        scalars: vec![FeatureInputScalar {
            id: "scalar".into(),
            parent: "lane".into(),
            feature_ref: Some("feature".into()),
            ordinal: 0,
            offset: 128,
            object_id: Some(1739),
            name: "d1-name".into(),
            value: Some(
                cadmpeg_ir::scalar::FiniteReal::new(0.007_137_4).expect("finite test scalar"),
            ),
            role: FeatureInputScalarRole::Driving,
            operands: Vec::new(),
            archive_class: None,
            archive_object_id: None,
        }],
        relation_bindings: Vec::new(),
        relation_instances: Vec::new(),
        body_selections: Vec::new(),
        edge_selections: Vec::new(),
        surface_selections: Vec::new(),
        generated_surface_identities: Vec::new(),
        references: Vec::new(),
        sketch_entities: Vec::new(),
    };
    enrich_history_parameters(&mut histories, [&lane], true);
    assert_eq!(
        histories[0].features[0].parameters["D1"],
        "<MOD-DIAM>7.1374"
    );
}

#[test]
fn parameter_indexes_match_the_class_name_and_scalar_scans() {
    let mut state = 0x2545_f491_u64;
    let mut next = |bound: u64| {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (state >> 33) % bound
    };
    let mut lane = FeatureInputLane {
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
        generated_surface_identities: Vec::new(),
        references: Vec::new(),
        sketch_entities: Vec::new(),
    };
    let features = ["feature-0", "feature-1", "feature-2"];
    for _ in 0..256 {
        lane.classes = (0..next(6))
            .map(|ordinal| FeatureInputClass {
                id: format!("class-{ordinal}"),
                parent: "lane".into(),
                ordinal: u32::try_from(ordinal).unwrap(),
                offset: next(40),
                name: "moLengthParameter_c".into(),
            })
            .collect();
        lane.names = (0..next(8))
            .map(|ordinal| FeatureInputName {
                id: format!("name-{ordinal}"),
                parent: "lane".into(),
                ordinal: u32::try_from(ordinal).unwrap(),
                offset: next(40),
                object_id: None,
                value: "D1".into(),
            })
            .collect();
        lane.scalars = (0..next(10))
            .map(|ordinal| FeatureInputScalar {
                id: format!("scalar-{ordinal}"),
                parent: "lane".into(),
                feature_ref: (next(3) == 0)
                    .then(|| features[usize::try_from(next(3)).unwrap()].to_owned()),
                ordinal: u32::try_from(ordinal).unwrap(),
                offset: next(40),
                object_id: Some(0),
                name: "name".into(),
                value: Some(cadmpeg_ir::scalar::FiniteReal::new(1.0).unwrap()),
                role: FeatureInputScalarRole::Native,
                operands: Vec::new(),
                archive_class: None,
                archive_object_id: None,
            })
            .collect();

        let declared = DeclaredParameters::new(&lane);
        for name in &lane.names {
            let expected = lane
                .classes
                .iter()
                .filter(|class| class.offset < name.offset)
                .max_by_key(|class| class.offset)
                .filter(|class| {
                    !lane.names.iter().any(|intervening| {
                        intervening.offset > class.offset && intervening.offset < name.offset
                    })
                });
            assert_eq!(
                declared.class_of(name).map(std::ptr::from_ref),
                expected.map(std::ptr::from_ref)
            );
        }
        let owners = ScalarOwners::new(&lane.scalars);
        for feature in features {
            let start = next(40);
            let end = (next(4) != 0).then(|| start + next(20));
            let expected = lane
                .scalars
                .iter()
                .enumerate()
                .filter(|(_, scalar)| {
                    scalar.feature_ref.as_deref() == Some(feature)
                        || (scalar.feature_ref.is_none()
                            && scalar.offset > start
                            && end.is_none_or(|end| scalar.offset < end))
                })
                .map(|(index, _)| index)
                .collect::<Vec<_>>();
            assert_eq!(owners.owned(feature, start, end), expected);
        }
    }
}

#[test]
fn extrude_depths_take_their_stored_metres_over_the_inch_display() {
    let extrude = |end_condition: &str, end_condition_2: Option<&str>| crate::records::Feature {
        id: "feature".into(),
        parent: "history".into(),
        xml_tag: "Extrusion".into(),
        tree_parent: None,
        source_id: FeatureSource::from_value(1738),
        ordinal: 0,
        name: "Boss-Extrude1".into(),
        kind: "Extrusion".into(),
        input_class: None,
        suppressed: false,
        parameters: BTreeMap::from([
            (cadmpeg_core::nonblank_literal!("D1"), "1.5".into()),
            (cadmpeg_core::nonblank_literal!("D2"), "6".into()),
        ]),
        dimension_properties: BTreeMap::default(),
        properties: BTreeMap::from([(
            cadmpeg_core::nonblank_literal!("EndCondition"),
            end_condition.to_owned(),
        )])
        .into_iter()
        .chain(end_condition_2.map(|condition| {
            (
                cadmpeg_core::nonblank_literal!("EndCondition2"),
                condition.to_owned(),
            )
        }))
        .collect(),
        text: None,
        content: vec![
            FeatureContent::Dimension("D1".into()),
            FeatureContent::Dimension("D2".into()),
        ],
    };
    let name = |id: &str, ordinal, offset, value: &str| FeatureInputName {
        id: id.into(),
        parent: "lane".into(),
        ordinal,
        offset,
        object_id: None,
        value: value.into(),
    };
    let scalar = |id: &str, ordinal, offset, name: &str, metres| FeatureInputScalar {
        id: id.into(),
        parent: "lane".into(),
        feature_ref: Some("feature".into()),
        ordinal,
        offset,
        object_id: Some(1739),
        name: name.into(),
        value: Some(cadmpeg_ir::scalar::FiniteReal::new(metres).expect("finite test scalar")),
        role: FeatureInputScalarRole::Native,
        operands: Vec::new(),
        archive_class: None,
        archive_object_id: None,
    };
    let lane = FeatureInputLane {
        id: "lane".into(),
        configuration: None,
        native_payload: vec![0; 160].into(),
        classes: Vec::new(),
        names: vec![
            FeatureInputName {
                object_id: ObjectId::from_value(1738),
                ..name("feature-name", 0, 0, "Boss-Extrude1")
            },
            name("d1-name", 1, 64, "D1"),
            name("d2-name", 2, 100, "D2"),
        ],
        scalars: vec![
            scalar("d1", 0, 128, "d1-name", 0.0381),
            scalar("d2", 1, 144, "d2-name", 0.1524),
        ],
        relation_bindings: Vec::new(),
        relation_instances: Vec::new(),
        body_selections: Vec::new(),
        edge_selections: Vec::new(),
        surface_selections: Vec::new(),
        generated_surface_identities: Vec::new(),
        references: Vec::new(),
        sketch_entities: Vec::new(),
    };
    let enriched = |end_condition, end_condition_2| {
        let mut histories = vec![FeatureHistory {
            id: "history".into(),
            part_name: None,
            properties: BTreeMap::default(),
            content: Vec::new(),
            configurations: Vec::new(),
            features: vec![extrude(end_condition, end_condition_2)],
        }];
        enrich_history_parameters(&mut histories, [&lane], true);
        histories.remove(0).features.remove(0).parameters
    };

    let second_blind = enriched("Blind", Some("Blind"));
    assert_eq!(second_blind["D1"], "38.1mm");
    assert_eq!(second_blind["D2"], "152.4mm");
    let two_sided = enriched("TwoSided", None);
    assert_eq!(two_sided["D1"], "38.1mm");
    assert_eq!(two_sided["D2"], "152.4mm");
    let one_sided = enriched("Blind", None);
    assert_eq!(one_sided["D1"], "38.1mm");
    assert_eq!(one_sided["D2"], "6");
}
