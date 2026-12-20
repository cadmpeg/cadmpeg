//! Compact selection projection tests.

use super::super::{bind_parameter_scalars, synthesize_display_relation_parameters};
use crate::records::{FeatureInputComponentPathEntry, FeatureInputLane};
use cadmpeg_ir::design::ids::FeatureId;
use std::collections::{BTreeMap, HashMap};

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
fn a_blend_with_no_edge_outside_its_mark_record_blends_the_record_edges() {
    let lane = blend_edge_fixture(vec![
        blend_edge_vector(0, [1, 4, 2, 3], true),
        blend_edge_vector(1, [4, 2, 1, 0], true),
    ]);
    assert_eq!(operand_paths(&lane), ["1,4,2,3", "4,2,1,0"]);
}

/// The paths of the record edges of the chamfer of `lane`, whose vectors
/// have the hops `hops` by vector id, and none where `hops` has no entry.
fn record_edge_paths(
    lane: &FeatureInputLane,
    hops: &HashMap<&str, Vec<Vec<u32>>>,
) -> Option<Vec<String>> {
    let selections = lane.edge_selections.iter().collect::<Vec<_>>();
    let edges = super::super::chamfer_record_edges(
        &selections,
        |vector: &crate::records::FeatureInputEdgeSelection| {
            hops.get(vector.id.as_str()).map_or(&[][..], Vec::as_slice)
        },
    )?;
    let path = crate::resolved_features::component_paths::compact_edge_path_value;
    Some(edges.into_iter().map(path).collect())
}

#[test]
fn a_chamfer_whose_one_edge_outside_its_mark_record_repeats_a_record_edge_takes_the_record_edges() {
    // The record lists the four chamfered edges, the edge list after it holds
    // no vectors, and the end block holds the last edge again.
    let lane = blend_edge_fixture(vec![
        blend_edge_vector(0, [2, 3, 1, 0], true),
        blend_edge_vector(1, [3, 4, 1, 0], true),
        blend_edge_vector(2, [4, 1, 1, 0], true),
        blend_edge_vector(3, [1, 2, 1, 0], true),
        blend_edge_vector(4, [1, 2, 1, 0], false),
    ]);
    assert_eq!(
        record_edge_paths(&lane, &HashMap::new()).unwrap(),
        ["2,3,1,0", "3,4,1,0", "4,1,1,0", "1,2,1,0"]
    );
}

#[test]
fn a_chamfer_with_other_edges_outside_its_mark_record_keeps_them() {
    let forms = [
        // The edge list holds the edge, and the end block holds it again.
        vec![
            blend_edge_vector(0, [1, 4, 2, 3], true),
            blend_edge_vector(1, [4, 2, 1, 0], true),
            blend_edge_vector(2, [4, 2, 1, 0], false),
            blend_edge_vector(3, [4, 2, 1, 0], false),
        ],
        // The edge outside the record is not one of its edges.
        vec![
            blend_edge_vector(0, [1, 4, 2, 3], true),
            blend_edge_vector(1, [4, 2, 1, 0], true),
            blend_edge_vector(2, [1, 2, 1, 4], false),
        ],
        // The record holds the one edge.
        vec![
            blend_edge_vector(0, [4, 2, 1, 0], true),
            blend_edge_vector(1, [4, 2, 1, 0], false),
        ],
        // The records hold the one edge twice.
        vec![
            blend_edge_vector(0, [4, 2, 1, 0], true),
            blend_edge_vector(1, [4, 2, 1, 0], true),
            blend_edge_vector(2, [4, 2, 1, 0], false),
        ],
    ];
    for vectors in forms {
        assert_eq!(
            record_edge_paths(&blend_edge_fixture(vectors), &HashMap::new()),
            None
        );
    }
}

#[test]
fn a_chamfer_whose_record_edges_share_a_path_takes_them_where_their_hops_name_other_edges() {
    // The records hold two references of one path, which name two edges by
    // their hops; the end block repeats the path.
    let lane = blend_edge_fixture(vec![
        blend_edge_vector(0, [2, 1, 1, 1], true),
        blend_edge_vector(1, [2, 1, 1, 1], true),
        blend_edge_vector(2, [2, 1, 1, 1], false),
    ]);
    let hops = HashMap::from([
        ("edge-0", vec![vec![74, 5, 100, 0, 11]]),
        ("edge-1", vec![vec![74, 5, 100, 0, 12]]),
    ]);
    assert_eq!(
        record_edge_paths(&lane, &hops).map(|paths| paths.len()),
        Some(2)
    );
    assert_eq!(record_edge_paths(&lane, &HashMap::new()), None);
}

#[test]
fn a_blend_naming_edges_by_paths_charges_the_unstated_generator() {
    let noted = |fillet| {
        let mut losses = Vec::new();
        super::super::note_blend_edge_generators(&[fillet], &[], &mut losses);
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

/// The face that `feature` generated in `role`, with `generator` where it
/// has one, and `index` where it has none.
fn generated_face(
    role: cadmpeg_ir::design::names::GenerationRole,
    generator: Option<&str>,
    index: u32,
) -> cadmpeg_ir::design::names::TopoName {
    use cadmpeg_ir::design::names::{Generator, NameKind, TopoName};
    let generator = generator.map(|name| {
        Generator::SketchEntity(
            cadmpeg_ir::design::ids::SketchEntityId::mint(format!("synthetic:test:id#{name}"))
                .expect("identity grammar"),
        )
    });
    TopoName::Generated {
        kind: NameKind::Face,
        feature: FeatureId::mint("synthetic:test:id#extrude").expect("identity grammar"),
        role: Some(role),
        index: generator.is_none().then_some(index),
        generator,
    }
}

/// The pick of the edge between `faces`, ending on `ends`.
fn bounded_pick(
    faces: [cadmpeg_ir::design::names::TopoName; 2],
    ends: Vec<cadmpeg_ir::design::names::TopoName>,
) -> cadmpeg_ir::design::selection::Picked {
    use cadmpeg_ir::design::names::TopoName;
    use cadmpeg_ir::design::selection::{PickTarget, Picked};
    Picked {
        target: PickTarget::Entity(TopoName::Bounded {
            faces: faces.into(),
            ends: ends.into_iter().collect(),
            index: None,
        }),
        context: None,
        native: None,
        domain: None,
        witness: None,
        resolved: None,
        resolution: None,
    }
}

/// The design's fillet of the edges `picks`.
fn fillet_picking(
    picks: Vec<cadmpeg_ir::design::selection::Picked>,
) -> cadmpeg_ir::design::feature::Feature {
    use cadmpeg_ir::design::feature::FeatureOperation;
    use cadmpeg_ir::design::ops::dressup::FilletSet;
    use cadmpeg_ir::design::selection::{Members, Picks};
    let mut feature = design_fillet(true);
    let FeatureOperation::Fillet(fillet) = &mut feature.definition.operation else {
        unreachable!("the fixture is a fillet");
    };
    let FilletSet::Edges { edges, .. } = &mut fillet.sets[0] else {
        unreachable!("the fixture rounds edges");
    };
    edges.picks = Picks::Named(Members::new(picks).expect("distinct picks"));
    feature
}

fn blend_losses(feature: cadmpeg_ir::design::feature::Feature) -> Vec<String> {
    let mut losses = Vec::new();
    super::super::note_blend_edge_generators(&[feature], &[], &mut losses);
    losses.into_iter().map(|loss| loss.message).collect()
}

#[test]
fn a_blend_whose_picked_faces_all_have_generators_charges_no_loss() {
    use cadmpeg_ir::design::names::GenerationRole::{End, Side, Start};
    let vertical = bounded_pick(
        [
            generated_face(Side, Some("four"), 4),
            generated_face(Side, Some("two"), 2),
        ],
        vec![generated_face(Start, None, 0), generated_face(End, None, 0)],
    );
    assert!(blend_losses(fillet_picking(vec![vertical])).is_empty());
    // A two-hop edge names its bounding faces alone.
    let two_hop = bounded_pick(
        [
            generated_face(Side, Some("four"), 4),
            generated_face(End, None, 0),
        ],
        Vec::new(),
    );
    assert!(blend_losses(fillet_picking(vec![two_hop])).is_empty());
}

#[test]
fn a_blend_loss_names_each_face_without_a_generator() {
    use cadmpeg_ir::design::names::{CodecName, GenerationRole};
    let side_without = bounded_pick(
        [
            generated_face(GenerationRole::Side, Some("four"), 4),
            generated_face(GenerationRole::Side, None, 2),
        ],
        vec![generated_face(GenerationRole::Start, None, 0)],
    );
    let other = CodecName::new(&cadmpeg_ir::codec_id!("sldprt"), "49").expect("class name");
    let unestablished = bounded_pick(
        [
            generated_face(GenerationRole::Side, Some("four"), 4),
            generated_face(GenerationRole::Other(other), None, 1),
        ],
        Vec::new(),
    );
    let losses = blend_losses(fillet_picking(vec![side_without, unestablished]));
    assert_eq!(losses.len(), 1);
    assert!(losses[0].contains("side face 2 has no unique sketch generator (1)"));
    assert!(losses[0].contains("face of class sldprt:49 has no established role (1)"));
    assert!(!losses[0].contains("side face 4"));
}

#[test]
fn a_blend_loss_names_a_pick_that_keeps_its_native_path() {
    let losses = blend_losses(design_fillet(true));
    assert_eq!(losses.len(), 1);
    assert!(losses[0].contains("edge keeps its native component path (1)"));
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
