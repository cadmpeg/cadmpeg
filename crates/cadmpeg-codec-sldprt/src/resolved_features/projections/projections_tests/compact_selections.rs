//! Compact selection projection tests.

use super::super::{bind_parameter_scalars, synthesize_display_relation_parameters};
use crate::records::{FeatureInputComponentPathEntry, FeatureInputLane};
use cadmpeg_ir::design::ids::FeatureId;
use std::collections::BTreeMap;

const EPS_VALUE: f64 = 1.0e-9;

fn parameter_scalar_binding_fixture() -> (
    Vec<crate::design_read::parameters::Parameter>,
    Vec<crate::design_read::nodes::Node>,
    Vec<crate::records::FeatureHistory>,
    Vec<FeatureInputLane>,
) {
    use crate::design_read::parameters::{Parameter, ParameterValue};
    use crate::records::{FeatureInputName, FeatureInputScalar, FeatureInputScalarRole};
    use cadmpeg_ir::design::ids::ParameterId;

    let feature = crate::design_read::nodes::Node {
        id: FeatureId::mint("synthetic:test:id#native-feature").expect("identity grammar"),
        name: None,
        suppressed: false,
        native_ref: "native-feature".into(),
        role: crate::design_read::nodes::Role::Other,
        component: None,
        references: Vec::new(),
        repeats: None,
    };
    let parameter = Parameter {
        id: ParameterId::mint("synthetic:test:id#bound-parameter").expect("identity grammar"),
        owner: Some(feature.id.clone()),
        ordinal: 0,
        name: "D1".into(),
        expression: "1".into(),
        display: None,
        value: Some(ParameterValue::Real(
            cadmpeg_ir::scalar::FiniteReal::new(1.0).unwrap(),
        )),
        dependencies: Vec::new(),
        properties: BTreeMap::new(),
        pmi: None,
        native_ref: None,
    };
    let history = crate::records::FeatureHistory {
        id: "history".into(),
        part_name: None,
        properties: BTreeMap::new(),
        content: Vec::new(),
        configurations: Vec::new(),
        features: vec![crate::records::Feature {
            id: "native-feature".into(),
            parent: "history".into(),
            xml_tag: "Feature".into(),
            tree_parent: None,
            source_id: None,
            ordinal: 0,
            name: "NativeFeature".into(),
            kind: "Feature".into(),
            input_class: None,
            suppressed: false,
            parameters: BTreeMap::new(),
            dimension_properties: BTreeMap::new(),
            properties: BTreeMap::new(),
            text: None,
            content: Vec::new(),
        }],
    };
    let lane = FeatureInputLane {
        id: "lane".into(),
        configuration: None,
        native_payload: Vec::new().into(),
        classes: Vec::new(),
        names: vec![
            FeatureInputName {
                id: "feature-name".into(),
                parent: "lane".into(),
                ordinal: 0,
                offset: 0,
                object_id: None,
                value: "NativeFeature".into(),
            },
            FeatureInputName {
                id: "parameter-name".into(),
                parent: "lane".into(),
                ordinal: 1,
                offset: 10,
                object_id: None,
                value: "D1".into(),
            },
        ],
        scalars: vec![FeatureInputScalar {
            id: "native-scalar".into(),
            parent: "lane".into(),
            feature_ref: Some("native-feature".into()),
            ordinal: 0,
            offset: 20,
            object_id: Some(0),
            name: "parameter-name".into(),
            value: Some(cadmpeg_ir::scalar::FiniteReal::new(2.0).unwrap()),
            role: FeatureInputScalarRole::Native,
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
    (vec![parameter], vec![feature], vec![history], vec![lane])
}

#[test]
fn parameter_scalar_binding_preserves_native_reference_and_value() {
    let (mut parameters, features, histories, lanes) = parameter_scalar_binding_fixture();
    bind_parameter_scalars(&mut parameters, &features, &histories, &lanes).expect("scalar binding");
    assert_eq!(parameters[0].native_ref.as_deref(), Some("native-scalar"));
    assert!(
        matches!(parameters[0].value, Some(crate::design_read::parameters::ParameterValue::Real(value))
        if value.get() == 2.0)
    );
}

#[test]
fn archive_length_class_types_a_raw_scalar_value_as_a_length() {
    use crate::design_read::parameters::ParameterValue;
    // With no display number the decoder writes the raw SI value (`0.00635`);
    // the archive walk read that value in a `moLengthParameter_c`, so it is
    // 6.35 mm. Without the class it stays a plain real.
    for (class, millimetres) in [
        (
            Some(crate::records::ArchiveParameterClass::Length),
            Some(6.35),
        ),
        (None, None),
    ] {
        let (mut parameters, features, histories, mut lanes) = parameter_scalar_binding_fixture();
        parameters[0].expression = "0.00635".into();
        parameters[0].value = Some(ParameterValue::Real(
            cadmpeg_ir::scalar::FiniteReal::new(0.00635).unwrap(),
        ));
        lanes[0].scalars[0].value = Some(cadmpeg_ir::scalar::FiniteReal::new(0.00635).unwrap());
        lanes[0].scalars[0].archive_class = class;
        bind_parameter_scalars(&mut parameters, &features, &histories, &lanes)
            .expect("scalar binding");
        match millimetres {
            Some(mm) => assert!(
                matches!(parameters[0].value, Some(ParameterValue::Length(value))
                    if (value.get() - mm).abs() < EPS_VALUE),
                "{:?}",
                parameters[0].value
            ),
            None => assert!(
                matches!(parameters[0].value, Some(ParameterValue::Real(_))),
                "{:?}",
                parameters[0].value
            ),
        }
    }
}

#[test]
fn tied_object_names_bind_unowned_scalars_to_the_later_history_feature() {
    let (parameters, features, mut histories, mut lanes) = parameter_scalar_binding_fixture();
    let native = histories[0].features[0].clone();
    histories[0].features = ["native-a", "native-b"]
        .map(|id| crate::records::Feature {
            id: id.into(),
            ..native.clone()
        })
        .to_vec();
    lanes[0].scalars[0].feature_ref = None;
    let features = ["native-a", "native-b"].map(|native| crate::design_read::nodes::Node {
        id: FeatureId::mint(format!("synthetic:test:id#{native}")).expect("identity grammar"),
        native_ref: native.into(),
        ..features[0].clone()
    });
    let parameters = features
        .each_ref()
        .map(|feature| crate::design_read::parameters::Parameter {
            id: cadmpeg_ir::design::ids::ParameterId::mint(format!("{}-parameter", feature.id))
                .expect("identity grammar"),
            owner: Some(feature.id.clone()),
            ..parameters[0].clone()
        });
    for _ in 0..32 {
        let mut bound = parameters.clone();
        bind_parameter_scalars(&mut bound, &features, &histories, &lanes).expect("scalar binding");
        assert_eq!(
            bound
                .each_ref()
                .map(|parameter| parameter.native_ref.as_deref()),
            [None, Some("native-scalar")]
        );
    }
}

fn display_relation_synthesis_fixture() -> (
    Vec<crate::design_read::parameters::Parameter>,
    Vec<crate::design_read::nodes::Node>,
    Vec<FeatureInputLane>,
) {
    use crate::records::{
        FeatureInputRelationFamily, FeatureInputRelationInstance, FeatureInputScalarRole,
    };
    let (_, features, _, mut lanes) = parameter_scalar_binding_fixture();
    lanes[0].scalars[0].role = FeatureInputScalarRole::Display;
    lanes[0].scalars[0].value = Some(cadmpeg_ir::scalar::FiniteReal::new(0.012).unwrap());
    lanes[0]
        .relation_instances
        .push(FeatureInputRelationInstance {
            id: "sldprt:feature-input:relation-instance#lane:10".into(),
            parent: "lane".into(),
            ordinal: 0,
            offset: 10,
            family: FeatureInputRelationFamily::PointPointDistance,
            class_ref: "class".into(),
            feature_ref: "native-feature".into(),
            scalars: crate::records::relation_scalars::RelationScalars::from_refs(
                vec!["native-scalar".into()],
                None,
                Some("native-scalar".into()),
            )
            .expect("display scalar relation"),
            operands: Vec::new(),
        });
    (Vec::new(), features, lanes)
}

#[test]
fn display_relation_synthesis_preserves_reference_parameter() {
    let (mut parameters, features, lanes) = display_relation_synthesis_fixture();
    synthesize_display_relation_parameters(&mut parameters, &features, &lanes)
        .expect("display relation synthesis");
    assert_eq!(parameters.len(), 1);
    assert_eq!(parameters[0].name, "D1@reference");
    assert_eq!(parameters[0].owner.as_ref(), Some(&features[0].id));
    assert_eq!(
        parameters[0]
            .properties
            .get("sldprt_relation_parameter_role"),
        Some(&"reference".into())
    );
}

fn empty_lane() -> FeatureInputLane {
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
        generated_surface_identities: Vec::new(),
        references: Vec::new(),
        sketch_entities: Vec::new(),
    }
}

/// A path of four local ids, as an edge vector of `fillet` whose terminal
/// feature is `extrude`.
fn blend_edge_vector(
    ordinal: u32,
    path: [u32; 4],
    mark_reference: bool,
) -> crate::records::FeatureInputEdgeSelection {
    crate::records::FeatureInputEdgeSelection {
        id: format!("edge-{ordinal}"),
        parent: "lane".into(),
        ordinal,
        offset: u64::from(ordinal) * 100,
        object_name_ref: "name".into(),
        feature_ref: "synthetic:test:record#fillet".into(),
        local_edge_ids: path.to_vec(),
        components: path
            .iter()
            .map(|id| FeatureInputComponentPathEntry {
                instance: Some(0x8118),
                type_signature: [0; 12].into(),
                local_id: Some(*id),
            })
            .collect(),
        references: Vec::new(),
        producer_feature_refs: vec!["extrude".into()],
        terminal_feature_ref: Some("extrude".into()),
        mark_reference,
    }
}

/// A fillet over an extrusion, and the lane holding `vectors`.
fn blend_edge_fixture(vectors: Vec<crate::records::FeatureInputEdgeSelection>) -> FeatureInputLane {
    let mut lane = empty_lane();
    lane.edge_selections = vectors;
    lane
}

/// The design's fillet, with edges that it names or leaves unread.
fn design_fillet(names: bool) -> cadmpeg_ir::design::feature::Feature {
    let picks = if names {
        cadmpeg_core::json!({"kind": "named", "value": [{"target": {"kind": "native", "value": {}}}]})
    } else {
        cadmpeg_core::json!({"kind": "unread"})
    };
    cadmpeg_core::serde_erase::json::from_value(cadmpeg_core::json!({
        "id": "synthetic:test:id#fillet", "native_ref": "synthetic:test:record#fillet",
        "definition": {"operation": {"kind": "fillet", "value": {
            "sets": [{"kind": "edges", "edges": {"at": {"kind": "input"}, "picks": picks},
                "section": {}, "hold": [null, null]}],
            "controls": {"corners": [], "limits": [], "transitions": []},
            "native_options": {}, "source_settings": {}}}}
    }))
    .unwrap()
}

fn operand_paths(lane: &FeatureInputLane) -> Vec<String> {
    let selections = lane.edge_selections.iter().collect::<Vec<_>>();
    let mut paths = Vec::new();
    for selection in super::super::operand_selections(&selections) {
        let path = crate::resolved_features::component_paths::compact_edge_path_value(selection);
        if !paths.contains(&path) {
            paths.push(path);
        }
    }
    paths
}

#[test]
fn a_blend_selects_the_edges_outside_its_mark_record() {
    // The mark record lists three edge references; the feature's own edge
    // list holds the one edge it blends, written twice.
    let lane = blend_edge_fixture(vec![
        blend_edge_vector(0, [1, 4, 2, 3], true),
        blend_edge_vector(1, [4, 2, 1, 0], true),
        blend_edge_vector(2, [1, 2, 1, 4], true),
        blend_edge_vector(3, [4, 2, 1, 0], false),
        blend_edge_vector(4, [4, 2, 1, 0], false),
    ]);
    assert_eq!(operand_paths(&lane), ["4,2,1,0"]);
}

#[test]
fn a_blend_with_no_edge_outside_its_mark_record_keeps_the_record_edges() {
    let lane = blend_edge_fixture(vec![
        blend_edge_vector(0, [1, 4, 2, 3], true),
        blend_edge_vector(1, [4, 2, 1, 0], true),
    ]);
    assert_eq!(operand_paths(&lane), ["1,4,2,3", "4,2,1,0"]);
    let mut losses = Vec::new();
    super::super::note_blend_edge_generators(
        &[design_fillet(true)],
        std::slice::from_ref(&lane),
        &[],
        &crate::resolved_features::side_generators::SideGenerators::default(),
        &crate::resolved_features::side_generators::LaneTagClasses::new(),
        &mut losses,
    );
    assert!(
        losses
            .iter()
            .any(|loss| loss.code.local_code() == "feature.blend-mark-references-assumed"),
        "the substitution of the record's references is charged"
    );
}

#[test]
fn a_blend_with_an_edge_outside_its_mark_record_assumes_no_references() {
    let lane = blend_edge_fixture(vec![
        blend_edge_vector(0, [1, 4, 2, 3], true),
        blend_edge_vector(1, [4, 2, 1, 0], false),
    ]);
    let mut losses = Vec::new();
    super::super::note_blend_edge_generators(
        &[design_fillet(true)],
        std::slice::from_ref(&lane),
        &[],
        &crate::resolved_features::side_generators::SideGenerators::default(),
        &crate::resolved_features::side_generators::LaneTagClasses::new(),
        &mut losses,
    );
    assert!(losses
        .iter()
        .all(|loss| loss.code.local_code() != "feature.blend-mark-references-assumed"));
}

#[test]
fn a_blend_naming_edges_by_paths_charges_the_unstated_generator() {
    let noted = |fillet| {
        let mut losses = Vec::new();
        super::super::note_blend_edge_generators(
            &[fillet],
            &[],
            &[],
            &crate::resolved_features::side_generators::SideGenerators::default(),
            &crate::resolved_features::side_generators::LaneTagClasses::new(),
            &mut losses,
        );
        losses
    };
    assert!(
        noted(design_fillet(false)).is_empty(),
        "an unresolved selection names no path"
    );
    let losses = noted(design_fillet(true));
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code.local_code(),
        "feature.blend-edge-generator-unstated"
    );
}

/// The lane of a blend over extrusion source 45: an end-face class declared
/// inline at 100 and a side-face class at 200, then tagged identities.
fn surface_class_lane(mut lane: FeatureInputLane) -> FeatureInputLane {
    let class = |offset: u64, name: &str| crate::records::FeatureInputClass {
        id: format!("class-{offset}"),
        parent: "lane".into(),
        ordinal: 0,
        offset,
        name: name.into(),
    };
    let identity = |offset: u64, instance: Option<u16>, local: u32| {
        crate::records::FeatureInputGeneratedSurfaceIdentity {
            id: format!("identity-{offset}"),
            parent: "lane".into(),
            ordinal: 0,
            offset,
            type_prefix: [0; 4].into(),
            feature_source_id: 45.try_into().expect("source id"),
            local_identity: local,
            components: vec![FeatureInputComponentPathEntry {
                instance,
                type_signature: [0; 12].into(),
                local_id: Some(local),
            }],
        }
    };
    lane.classes = vec![
        class(100, "moEndFaceSurfIdRep_c"),
        class(200, "moFromSktEntSurfIdRep_c"),
    ];
    lane.generated_surface_identities = vec![
        identity(128, None, 0),
        identity(231, None, 6),
        identity(300, Some(0x814e), 4),
        identity(320, Some(0x814e), 2),
        identity(400, Some(0x814b), 1),
    ];
    lane
}

fn extrusion_history() -> crate::records::FeatureHistory {
    crate::records::FeatureHistory {
        id: "history".into(),
        part_name: None,
        properties: BTreeMap::new(),
        content: Vec::new(),
        configurations: Vec::new(),
        features: vec![crate::records::Feature {
            id: "extrude".into(),
            parent: "history".into(),
            xml_tag: "Feature".into(),
            tree_parent: None,
            source_id: crate::records::FeatureSource::from_value(45),
            ordinal: 0,
            name: String::new(),
            kind: "Feature".into(),
            input_class: None,
            suppressed: false,
            parameters: BTreeMap::new(),
            dimension_properties: BTreeMap::new(),
            properties: BTreeMap::new(),
            text: None,
            content: Vec::new(),
        }],
    }
}

#[test]
fn a_blend_whose_path_faces_all_have_generators_charges_no_loss() {
    use crate::resolved_features::side_generators::SideGenerators;

    let mut vector = blend_edge_vector(0, [4, 2, 1, 0], false);
    for (component, instance) in vector
        .components
        .iter_mut()
        .zip([0x814e, 0x814e, 0x814b, 0x814b])
    {
        component.instance = Some(instance);
    }
    let lane = blend_edge_fixture(vec![vector]);
    let lane = surface_class_lane(lane);
    let histories = [extrusion_history()];
    let settled = |generators: &SideGenerators| {
        let mut losses = Vec::new();
        super::super::note_blend_edge_generators(
            &[design_fillet(true)],
            std::slice::from_ref(&lane),
            &histories,
            generators,
            &crate::resolved_features::side_generators::LaneTagClasses::new(),
            &mut losses,
        );
        losses.len()
    };
    let entity = |name: &str| {
        cadmpeg_ir::design::ids::SketchEntityId::mint(format!("synthetic:test:id#{name}"))
            .expect("identity grammar")
    };
    let both = SideGenerators::default()
        .with_face(45, 4, entity("four"))
        .with_face(45, 2, entity("two"));
    assert_eq!(settled(&both), 0);
    let one = SideGenerators::default().with_face(45, 4, entity("four"));
    assert_eq!(settled(&one), 1);
    let mut losses = Vec::new();
    super::super::note_blend_edge_generators(
        &[design_fillet(true)],
        &[lane],
        &histories,
        &one,
        &crate::resolved_features::side_generators::LaneTagClasses::new(),
        &mut losses,
    );
    assert_eq!(losses.len(), 1);
    assert!(losses[0]
        .message
        .contains("component 1: side face 2 has no unique sketch generator"));
    assert!(!losses[0].message.contains("component 0:"));
}

#[test]
fn blend_generator_loss_states_each_missing_input() {
    let note = |feature, lanes: &[FeatureInputLane]| {
        let mut losses = Vec::new();
        super::super::note_blend_edge_generators(
            &[feature],
            lanes,
            &[],
            &crate::resolved_features::side_generators::SideGenerators::default(),
            &crate::resolved_features::side_generators::LaneTagClasses::new(),
            &mut losses,
        );
        losses.remove(0).message
    };
    let mut feature = design_fillet(true);
    feature.native_ref = None;
    assert!(note(feature, &[]).contains("native feature owner is unresolved"));
    assert!(note(design_fillet(true), &[]).contains("native edge operands are unresolved"));
    let lane = blend_edge_fixture(vec![blend_edge_vector(0, [4, 2, 1, 0], false)]);
    assert!(note(design_fillet(true), std::slice::from_ref(&lane))
        .contains("surface identity classes are unresolved"));
    let lane = surface_class_lane(lane);
    assert!(note(design_fillet(true), &[lane]).contains("terminal producer source is unresolved"));
}

#[test]
fn blend_reason_summary_counts_duplicates_and_limits_items() {
    let reasons = (0..20)
        .flat_map(|at| [format!("reason {at}"), format!("reason {at}")])
        .collect::<Vec<_>>();
    let text = super::super::summarize_generator_reasons(&reasons);
    assert_eq!(text.matches("(2)").count(), 8);
    assert!(text.ends_with("12 more reason kinds"));
    let long = super::super::summarize_generator_reasons(&["x".repeat(10_000)]);
    assert!(long.len() < 200);
}
