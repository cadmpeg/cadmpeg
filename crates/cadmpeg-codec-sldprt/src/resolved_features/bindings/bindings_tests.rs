//! Tests for the `bindings` module.

use super::{
    bind_detached_legacy_sketch_objects, bind_scalar_operands_beside, bind_shared_sketch_objects,
    bind_unresolved_detached_sketch_objects, finalize_lane_bindings,
};
use crate::records::FeatureSource;
use crate::records::ObjectId;
use crate::records::{
    Feature as NativeFeature, FeatureHistory, FeatureInputClass, FeatureInputComponentPathEntry,
    FeatureInputGeneratedSurfaceIdentity, FeatureInputLane, FeatureInputName, FeatureInputOperand,
    FeatureInputOperandKind, FeatureInputScalar, FeatureInputScalarRole, SketchInputEntity,
    SketchInputKind,
};
use crate::resolved_features::relation_records::NO_DIMENSION;
use crate::test_support::history::bare_feature;
use crate::test_support::history::bare_lane;
use crate::test_support::history::history;
use cadmpeg_test_support::ids::mint;
use std::collections::{BTreeMap, HashSet};

#[test]
fn circular_pattern_seed_binds_from_generated_identity_path() {
    let signature = |source: u32, identity: u32| {
        let mut signature = [0; 12];
        signature[4..8].copy_from_slice(&source.to_le_bytes());
        signature[8..12].copy_from_slice(&identity.to_le_bytes());
        signature
    };
    let pattern_native = NativeFeature {
        id: "pattern-native".into(),
        parent: "history".into(),
        xml_tag: "Feature".into(),
        tree_parent: None,
        source_id: FeatureSource::from_value(228),
        ordinal: 1,
        name: "CirPattern1".into(),
        kind: "CirPattern".into(),
        input_class: Some("moCirPattern_c".into()),
        suppressed: false,
        parameters: BTreeMap::new(),
        dimension_properties: BTreeMap::new(),
        properties: BTreeMap::new(),
        text: None,
        content: Vec::new(),
    };
    let seed_native = NativeFeature {
        id: "seed-native".into(),
        parent: "history".into(),
        xml_tag: "Feature".into(),
        tree_parent: None,
        source_id: FeatureSource::from_value(224),
        ordinal: 0,
        name: "HoleWizard1".into(),
        kind: "HoleWizard".into(),
        input_class: Some("moHoleWzd_c".into()),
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
        features: vec![pattern_native, seed_native],
    };
    let lane = FeatureInputLane {
        native_payload: vec![0; 256].into(),
        names: vec![FeatureInputName {
            id: "pattern-name".into(),
            parent: "lane".into(),
            ordinal: 0,
            offset: 100,
            object_id: ObjectId::from_value(228),
            value: "CirPattern1".into(),
        }],
        generated_surface_identities: vec![FeatureInputGeneratedSurfaceIdentity {
            id: "identity".into(),
            parent: "lane".into(),
            ordinal: 0,
            offset: 150,
            type_prefix: [0xc2, 0x83, 0xfb, 0x08].into(),
            feature_source_id: 224_u32.try_into().unwrap(),
            local_identity: 2,
            components: vec![
                FeatureInputComponentPathEntry {
                    instance: Some(0x8aaa),
                    type_signature: signature(228, 1).into(),
                    local_id: None,
                },
                FeatureInputComponentPathEntry {
                    instance: Some(0x89c9),
                    type_signature: signature(224, 2).into(),
                    local_id: Some(2),
                },
            ],
        }],
        ..bare_lane("lane")
    };
    let operands = crate::resolved_features::patterns::pattern_operands(
        &[],
        std::slice::from_ref(&history),
        std::slice::from_ref(&lane),
        None,
        &mut crate::resolved_features::stream_votes::StreamVotes::new(None),
    )
    .unwrap();
    let pattern = &operands["pattern-native"];
    assert_eq!(
        pattern
            .seeds
            .iter()
            .map(|seed| seed.id.as_str())
            .collect::<Vec<_>>(),
        ["seed-native"]
    );
    assert!(pattern.axes.is_empty());
    let mut history = history;
    let mut lane = lane;
    let mut second = history.features[1].clone();
    second.id = "second-seed".into();
    second.source_id = FeatureSource::from_value(220);
    second.name = "Seed2".into();
    history.features.push(second);
    let mut identity = lane.generated_surface_identities[0].clone();
    identity.feature_source_id = 220_u32.try_into().unwrap();
    identity.components[1].type_signature = signature(220, 2).into();
    lane.generated_surface_identities.push(identity);
    let operands = crate::resolved_features::patterns::pattern_operands(
        &[],
        std::slice::from_ref(&history),
        std::slice::from_ref(&lane),
        None,
        &mut crate::resolved_features::stream_votes::StreamVotes::new(None),
    )
    .unwrap();
    assert_eq!(
        operands["pattern-native"]
            .seeds
            .iter()
            .map(|seed| seed.id.as_str())
            .collect::<Vec<_>>(),
        ["seed-native", "second-seed"]
    );
    let mut other_history = history.clone();
    other_history.id = "other-history".into();
    other_history.features.remove(0);
    for feature in &mut other_history.features {
        feature.parent = other_history.id.clone();
        feature.id.push_str("-other");
    }
    let histories = [history, other_history];
    let operands = crate::resolved_features::patterns::pattern_operands(
        &[],
        &histories,
        std::slice::from_ref(&lane),
        None,
        &mut crate::resolved_features::stream_votes::StreamVotes::new(None),
    )
    .unwrap();
    assert_eq!(operands["pattern-native"].seeds[0].id, "seed-native");
}

#[test]
fn detached_spatial_relation_group_binds_by_its_complete_dimension_signature() {
    let feature = NativeFeature {
        id: "spatial".into(),
        parent: "history".into(),
        xml_tag: "Sketch".into(),
        tree_parent: None,
        source_id: FeatureSource::from_value(7),
        ordinal: 0,
        name: "Position".into(),
        kind: "3DSketch".into(),
        input_class: Some("mo3DProfileFeature_c".into()),
        suppressed: false,
        parameters: BTreeMap::from([
            (cadmpeg_core::nonblank_literal!("D1"), "10".into()),
            (cadmpeg_core::nonblank_literal!("D2"), "20".into()),
            (cadmpeg_core::nonblank_literal!("D3"), "30".into()),
            (cadmpeg_core::nonblank_literal!("Mode"), "authored".into()),
        ]),
        dimension_properties: BTreeMap::new(),
        properties: BTreeMap::new(),
        text: None,
        content: Vec::new(),
    };
    let class = |offset, name: &str| FeatureInputClass {
        id: format!("class-{offset}"),
        parent: "sldprt:feature-input:config-objects#1".into(),
        ordinal: 0,
        offset,
        name: name.into(),
    };
    let name = |index, value: &str| FeatureInputName {
        id: format!("name-{index}"),
        parent: "sldprt:feature-input:config-objects#1".into(),
        ordinal: index,
        offset: 250 + u64::from(index),
        object_id: None,
        value: value.into(),
    };
    let scalar = |index, value| FeatureInputScalar {
        id: format!("scalar-{index}"),
        parent: "sldprt:feature-input:config-objects#1".into(),
        feature_ref: None,
        ordinal: index,
        offset: 300 + 20 * u64::from(index),
        object_id: Some(index),
        name: format!("name-{index}"),
        value: Some(cadmpeg_ir::scalar::FiniteReal::new(value).expect("finite test scalar")),
        role: FeatureInputScalarRole::Driving,
        operands: Vec::new(),
        archive_class: None,
        archive_object_id: None,
    };
    let entity = |id: &str, offset| {
        let marker_id: String = id.into();
        let marker_parent: String = "sldprt:feature-input:config-objects#1".into();
        let mut constructed_marker =
            SketchInputEntity::new(marker_id, marker_parent, 0, offset, SketchInputKind::Point);
        constructed_marker.feature_ref = None;
        constructed_marker = constructed_marker.with_test_identity(Some(1), None);
        constructed_marker.state_value = cadmpeg_ir::scalar::FiniteReal::new(1.0);
        constructed_marker.coordinates_m = None;
        constructed_marker.links = None;
        constructed_marker
    };
    let mut lane = FeatureInputLane {
        configuration: Some("0".into()),
        native_payload: vec![0; 700].into(),
        classes: vec![
            class(100, "moRelMgr_c"),
            class(200, "sg3DPlaneHandle"),
            class(500, "suObList"),
        ],
        names: vec![name(0, "D1"), name(1, "D2"), name(2, "D3")],
        scalars: vec![scalar(0, 0.01), scalar(1, 0.02), scalar(2, 0.03)],
        sketch_entities: vec![entity("inside", 150), entity("outside", 550)],
        ..bare_lane("sldprt:feature-input:config-objects#1")
    };
    let history = FeatureHistory {
        id: "history".into(),
        part_name: None,
        properties: BTreeMap::new(),
        content: Vec::new(),
        configurations: Vec::new(),
        features: vec![feature.clone()],
    };

    bind_detached_legacy_sketch_objects(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        std::slice::from_ref(&history),
        &HashSet::default(),
        &mut lane,
    )
    .unwrap();
    assert_eq!(
        lane.sketch_entities[0].feature_ref.as_deref(),
        Some("spatial")
    );
    assert_eq!(lane.sketch_entities[1].feature_ref, None);
    assert!(lane
        .scalars
        .iter()
        .all(|scalar| scalar.feature_ref.as_deref() == Some("spatial")));

    let mut ambiguous = lane;
    for entity in &mut ambiguous.sketch_entities {
        entity.feature_ref = None;
    }
    for scalar in &mut ambiguous.scalars {
        scalar.feature_ref = None;
    }
    let mut second = feature;
    second.id = "other-spatial".into();
    let mut ambiguous_history = history;
    ambiguous_history.features.push(second);
    bind_detached_legacy_sketch_objects(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        std::slice::from_ref(&ambiguous_history),
        &HashSet::default(),
        &mut ambiguous,
    )
    .unwrap();
    assert!(ambiguous
        .sketch_entities
        .iter()
        .all(|entity| entity.feature_ref.is_none()));
}

const CONFIG_LANE: &str = "sldprt:feature-input:config-objects#1";

fn user_sketch(id: &str, source: u32, ordinal: u32, name: &str) -> NativeFeature {
    NativeFeature {
        xml_tag: "Sketch".into(),
        source_id: FeatureSource::from_value(source),
        ordinal,
        name: name.into(),
        kind: "ProfileFeature".into(),
        input_class: Some("moProfileFeature_c".into()),
        ..bare_feature(id)
    }
}

fn detached_point(lane: &str, id: &str, offset: u64) -> SketchInputEntity {
    let mut point = SketchInputEntity::new(
        String::from(id),
        String::from(lane),
        0,
        offset,
        SketchInputKind::Point,
    );
    point.feature_ref = None;
    point.with_test_identity(Some(1), None)
}

fn feature_input_lane(
    id: &str,
    length: usize,
    classes: Vec<FeatureInputClass>,
    names: Vec<FeatureInputName>,
    sketch_entities: Vec<SketchInputEntity>,
) -> FeatureInputLane {
    FeatureInputLane {
        native_payload: vec![0; length].into(),
        classes,
        names,
        sketch_entities,
        ..bare_lane(id)
    }
}

fn handle_lane(length: usize, handle: u64, points: &[(&str, u64)]) -> FeatureInputLane {
    feature_input_lane(
        CONFIG_LANE,
        length,
        vec![FeatureInputClass {
            id: "handle".into(),
            parent: CONFIG_LANE.into(),
            ordinal: 0,
            offset: handle,
            name: "moFeatureDimHandle_c".into(),
        }],
        Vec::new(),
        points
            .iter()
            .map(|&(id, offset)| detached_point(CONFIG_LANE, id, offset))
            .collect(),
    )
}

fn detached_owners(
    history: &FeatureHistory,
    represented: &HashSet<String>,
    mut lane: FeatureInputLane,
) -> Vec<Option<String>> {
    bind_detached_legacy_sketch_objects(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        std::slice::from_ref(history),
        represented,
        &mut lane,
    )
    .unwrap();
    lane.sketch_entities
        .iter()
        .map(|entity| entity.feature_ref.clone())
        .collect()
}

#[test]
fn a_sketch_alias_owns_no_detached_run_where_the_other_owners_pair_with_the_runs() {
    let history = |alias: &str| {
        history(vec![
            user_sketch("drawn", 3, 0, "Sketch1"),
            user_sketch("alias", 5, 1, alias),
        ])
    };
    let owners = |history: &FeatureHistory, bases: Vec<NativeFeature>| {
        let mut history = history.clone();
        let represented = bases
            .iter()
            .map(|base| base.id.clone())
            .collect::<HashSet<_>>();
        history.features.extend(bases);
        let lane = handle_lane(12_000, 50, &[("a", 100), ("b", 200)]);
        detached_owners(&history, &represented, lane)
    };
    let base = |id: &str, source: u32| user_sketch(id, source, 2, "Sketch3");
    let drawn = Some("drawn".to_owned());
    assert_eq!(
        owners(&history("Sketch3<5>"), vec![base("base", 4)]),
        [drawn.clone(), drawn]
    );
    assert_eq!(owners(&history("Sketch3<5>"), Vec::new()), [None, None]);
    let mut differing = base("base", 4);
    differing.parameters.insert(
        cadmpeg_core::text::NonBlankString::new("D1").unwrap(),
        "0.01".into(),
    );
    assert_eq!(
        owners(&history("Sketch3<5>"), vec![differing]),
        [None, None]
    );
    let mut reclassed = base("base", 4);
    reclassed.input_class = Some("moSketch_c".into());
    assert_eq!(
        owners(&history("Sketch3<5>"), vec![reclassed]),
        [None, None]
    );
    assert_eq!(
        owners(
            &history("Sketch3<5>"),
            vec![base("base", 4), base("second-base", 6)]
        ),
        [None, None]
    );
}

#[test]
fn a_sketch_that_a_main_lane_represents_owns_no_detached_run_after_projection() {
    use crate::design_read::nodes::{Node, Role};
    use cadmpeg_ir::design::ids::{FeatureId, SketchId};
    const MAIN_LANE: &str = "sldprt:feature-input:resolved-features#1";
    let history = history(vec![
        user_sketch("drawn", 3, 0, "Sketch2"),
        user_sketch("detached", 4, 1, "Sketch3"),
    ]);
    let mut main_point = detached_point(MAIN_LANE, "main", 40);
    main_point.coordinates_m = cadmpeg_ir::scalar::FiniteVector::new([0.01, 0.02]);
    let main = feature_input_lane(
        MAIN_LANE,
        200,
        Vec::new(),
        vec![FeatureInputName {
            id: "name".into(),
            parent: MAIN_LANE.into(),
            ordinal: 0,
            offset: 20,
            object_id: None,
            value: "Sketch2".into(),
        }],
        vec![main_point],
    );
    let mut lanes = [feature_input_lane(
        CONFIG_LANE,
        400,
        Vec::new(),
        Vec::new(),
        vec![detached_point(CONFIG_LANE, "run", 100)],
    )];
    let node = |id: &str, native_ref: &str, role| Node {
        id: FeatureId::mint(id).expect("identity grammar"),
        name: None,
        suppressed: false,
        native_ref: native_ref.into(),
        role,
        references: Vec::new(),
        repeats: None,
    };
    let nodes = [
        node("synthetic:test:id#drawn", "drawn", Role::Sketch(None)),
        node(
            "synthetic:test:id#detached",
            "detached",
            Role::Sketch(Some(mint::<SketchId>("synthetic:test:id#sketch"))),
        ),
    ];
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let linear = cadmpeg_ir::units::Tolerances::default().linear;
    bind_scalar_operands_beside(
        &ctx,
        std::slice::from_ref(&history),
        &mut lanes,
        std::slice::from_ref(&main),
        linear,
        NO_DIMENSION,
    )
    .unwrap();

    bind_unresolved_detached_sketch_objects(
        &ctx,
        &nodes,
        std::slice::from_ref(&history),
        &mut lanes,
        std::slice::from_ref(&main),
        linear,
        NO_DIMENSION,
    )
    .unwrap();

    assert_eq!(
        lanes[0].sketch_entities[0].feature_ref.as_deref(),
        Some("detached")
    );
}

/// The profiles name the sketch objects of the earlier stream, in another order than that of the
/// source identifiers.
#[test]
fn the_records_of_a_sketch_object_follow_the_profile_that_names_it() {
    use crate::carchive::reader::{WalkedRecordKind, WalkedSketch};
    use crate::resolved_features::profiles::ExactProfiles;
    use crate::test_support::carchive::walk_of;

    const MAIN_LANE: &str = "sldprt:feature-input:resolved-features#1";
    let history = history(vec![
        user_sketch("first", 3, 0, "Sketch1"),
        user_sketch("second", 4, 1, "Sketch2"),
    ]);
    let owners = |named: [(&str, u32); 2]| {
        let points = [("a", 100), ("b", 9000)];
        let mut configs = [handle_lane(12_000, 11_000, &points)];
        let main = feature_input_lane(MAIN_LANE, 200, Vec::new(), Vec::new(), Vec::new());
        assert_eq!(main.configuration, configs[0].configuration);
        let mut exact = ExactProfiles::default();
        let named = named.map(|(name, index)| (name.to_owned(), index));
        walk_of(&mut exact, MAIN_LANE).shared_sketches = named.to_vec();
        let object = |index, record| WalkedSketch {
            at: record,
            index: Some(index),
            records: vec![(record, WalkedRecordKind::Point)],
            ..WalkedSketch::default()
        };
        walk_of(&mut exact, CONFIG_LANE).sketches = vec![object(7, 100), object(8, 9000)];
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        let histories = std::slice::from_ref(&history);
        let represented = HashSet::new();
        bind_detached_legacy_sketch_objects(&ctx, histories, &represented, &mut configs[0])
            .unwrap();
        let linear = cadmpeg_ir::units::Tolerances::default().linear;
        bind_shared_sketch_objects(histories, &mut configs, &[main], &exact, linear).unwrap();
        let entities = configs[0].sketch_entities.iter();
        entities
            .map(|entity| entity.feature_ref.clone().unwrap())
            .collect::<Vec<_>>()
    };
    let paired = [("Sketch1", 7), ("Sketch2", 8)];
    assert_eq!(owners(paired), ["first", "second"]);
    let crossed = [("Sketch1", 8), ("Sketch2", 7)];
    assert_eq!(owners(crossed), ["second", "first"]);
    // The object of `Sketch2` alone, whose records the other feature holds by order.
    let alone = [("Sketch2", 7), ("Sketch9", 8)];
    assert_eq!(owners(alone), ["second", "second"]);
    // One object with two features.
    let doubled = [("Sketch1", 8), ("Sketch2", 8)];
    assert_eq!(owners(doubled), ["first", "second"]);
}

/// A feature that holds no marker any more leaves its scalar without the marker it named.
#[test]
fn a_scalar_of_a_feature_without_markers_names_none() {
    let history = history(vec![user_sketch("first", 3, 0, "Sketch1")]);
    let mut lane = handle_lane(200, 150, &[("a", 100)]);
    let operand = FeatureInputOperand {
        offset: 0,
        reference_ref: String::new(),
        kind: FeatureInputOperandKind::D6,
        entity_index: 0,
        entity_ref: Some("a".into()),
    };
    lane.scalars = vec![FeatureInputScalar {
        id: "scalar".into(),
        parent: CONFIG_LANE.into(),
        feature_ref: Some("first".into()),
        ordinal: 0,
        offset: 50,
        object_id: Some(1),
        name: "name".into(),
        value: None,
        role: FeatureInputScalarRole::Driving,
        operands: vec![operand],
        archive_class: None,
        archive_object_id: None,
    }];
    let linear = cadmpeg_ir::units::Tolerances::default().linear;
    finalize_lane_bindings(
        std::slice::from_ref(&history),
        &mut lane,
        linear,
        NO_DIMENSION,
    )
    .unwrap();
    assert_eq!(lane.scalars[0].operands[0].entity_ref, None);
}

#[test]
fn a_sketch_of_another_element_name_owns_its_detached_run() {
    let other = NativeFeature {
        xml_tag: "Feature".into(),
        ..user_sketch("second", 4, 1, "Sketch2")
    };
    let history = history(vec![user_sketch("first", 3, 0, "Sketch1"), other]);
    let lane = handle_lane(12_000, 11_000, &[("a", 100), ("b", 9000)]);
    assert_eq!(
        detached_owners(&history, &HashSet::new(), lane),
        [Some("first".to_owned()), Some("second".to_owned())]
    );
}
