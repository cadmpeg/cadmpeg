// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::features::{FeatureDefinition, FeatureOperation};
use cadmpeg_ir::ids::OccurrenceId;
use cadmpeg_ir::transform::Transform;

use crate::records::feature::scope_joint::{Operand, ScopeJoint};

#[test]
fn an_omitted_nested_placement_keeps_an_unbound_joint_native_and_its_feature_valid() {
    let id = OccurrenceId::mint("f3d:model:occurrence#member").unwrap();
    let occurrence = cadmpeg_ir::products::Occurrence::new(
        id.clone(),
        cadmpeg_ir::ids::ProductDefinitionId::mint(format!("{id}/unresolved")).unwrap(),
        Some(Transform::identity()),
    );
    let joint = |key: &str, residual: Vec<String>| {
        ScopeJoint::fixed(
            &format!("f3d:model:joint#{key}"),
            &format!("f3d:scope#{key}"),
            [
                Operand::occurrence(id.clone(), "member".to_owned(), residual),
                Operand::root("root".to_owned(), Vec::new()),
            ],
        )
    };
    let omitted = joint("omitted", vec!["omitted-child-key".to_owned()]);
    let bound = joint("bound", Vec::new());
    let feature = cadmpeg_ir::features::Feature {
        product_definition: None,
        id: cadmpeg_ir::features::FeatureId::mint("f3d:model:feature#joint").unwrap(),
        ordinal: 0,
        name: None,
        suppressed: None,
        dependencies: cadmpeg_ir::features::selections::DistinctMembers::default(),
        source_properties: std::collections::BTreeMap::new(),
        source_tag: Some("Assemble".to_owned()),
        source_text: None,
        source_content: cadmpeg_ir::features::FeatureContent::default(),
        evaluation: cadmpeg_ir::features::evaluation::FeatureEvaluation::from_definition(
            FeatureDefinition::Operation(FeatureOperation::AssemblyJoint {}),
        ),
        native_ref: Some(omitted.scope.clone()),
    };
    let mut model = cadmpeg_ir::document::Model::default();
    model
        .product_definitions
        .push(cadmpeg_ir::products::ProductDefinition::new(
            occurrence.prototype.clone(),
            cadmpeg_ir::products::Storage::External(
                cadmpeg_ir::products::ExternalDocument::default(),
            ),
        ));
    model.occurrences.push(occurrence);
    crate::tree::place_top_level(&mut model, id.clone());
    model.features.push(feature);
    let mut external = joint("external", Vec::new());
    external.connectors[0].operand = Operand::external(
        Some(cadmpeg_core::nonblank_literal!("unbound-document")),
        "external-member".to_owned(),
        Vec::new(),
    );
    let mut partial = joint("partial", Vec::new());
    partial.connectors[0].operand = Operand::external(
        None,
        "f3d:Design/BulkStream.dat:design-record#10".to_owned(),
        Vec::new(),
    );
    let decoded = vec![omitted, bound.clone(), external, partial.clone()];
    let mut joints = decoded.clone();
    let mut losses = Vec::new();
    super::super::omit_unbound_member_joints(
        &mut model,
        &mut joints,
        &std::collections::BTreeSet::new(),
        &mut losses,
    );
    assert_eq!(joints, decoded);
    assert!(losses.is_empty());
    let members = std::collections::BTreeSet::from([id.clone()]);
    let mut losses = Vec::new();
    super::super::omit_unbound_member_joints(&mut model, &mut joints, &members, &mut losses);
    assert_eq!(joints, [bound, partial]);
    assert!(matches!(
        model.features[0].evaluation.definition(),
        FeatureDefinition::Operation(FeatureOperation::Native { .. })
    ));
    assert_eq!(losses.len(), 2);
    assert!(losses
        .iter()
        .all(|loss| loss.code == crate::loss::F3dLossCode::AssemblyJointUnprojected.kind()));
    let mut ir = cadmpeg_ir::CadIr::empty();
    ir.model = model;
    let validation = cadmpeg_ir::validate_neutral(&ir, losses).unwrap();
    assert!(validation.is_ok(), "{validation:#?}");
}

#[test]
fn a_joint_whose_scope_lost_its_first_joint_is_refused() {
    let member = OccurrenceId::mint("f3d:model:occurrence#member").unwrap();
    let joint = |key: &str, scope: &str, residual: &[&str]| {
        ScopeJoint::fixed(
            &format!("f3d:model:joint#{key}"),
            &format!("f3d:scope#{scope}"),
            [
                Operand::occurrence(
                    member.clone(),
                    "member".to_owned(),
                    residual.iter().map(|key| (*key).to_owned()).collect(),
                ),
                Operand::root("root".to_owned(), Vec::new()),
            ],
        )
    };
    let mut joints = vec![
        joint("group", "group", &["omitted-child-key"]),
        joint("group:2", "group", &[]),
        joint("pair", "pair", &[]),
        joint("pair:2", "pair", &["omitted-child-key"]),
        joint("pair:3", "pair", &[]),
    ];
    super::super::omit_unbound_member_joints(
        &mut cadmpeg_ir::document::Model::default(),
        &mut joints,
        &std::collections::BTreeSet::from([member.clone()]),
        &mut Vec::new(),
    );
    assert_eq!(
        joints
            .iter()
            .map(|joint| (joint.id.as_str(), joint.refused))
            .collect::<Vec<_>>(),
        [
            ("f3d:model:joint#group:2", true),
            ("f3d:model:joint#pair", false),
            ("f3d:model:joint#pair:3", false),
        ]
    );
}

#[test]
fn a_path_inside_a_placed_member_survives_an_omitted_sibling_reference() {
    let placed = OccurrenceId::mint("f3d:model:occurrence#placed").unwrap();
    let occurrence = cadmpeg_ir::products::Occurrence::new(
        placed.clone(),
        cadmpeg_ir::ids::ProductDefinitionId::mint(format!("{placed}/unresolved")).unwrap(),
        Some(Transform::identity()),
    );
    let joint = ScopeJoint::fixed(
        "f3d:model:joint#inside",
        "f3d:scope#inside",
        [
            Operand::occurrence(
                placed.clone(),
                "placed".to_owned(),
                vec!["inner-key".to_owned()],
            ),
            Operand::root("root".to_owned(), Vec::new()),
        ],
    );
    let mut model = cadmpeg_ir::document::Model::default();
    model.occurrences.push(occurrence);
    let mut joints = vec![joint.clone()];
    let other_member = OccurrenceId::mint("f3d:model:occurrence#other-member").unwrap();
    let mut losses = Vec::new();
    super::super::omit_unbound_member_joints(
        &mut model,
        &mut joints,
        &std::collections::BTreeSet::from([other_member]),
        &mut losses,
    );
    assert_eq!(joints, [joint]);
    assert!(losses.is_empty());
}
