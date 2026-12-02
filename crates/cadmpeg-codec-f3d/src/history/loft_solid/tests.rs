// SPDX-License-Identifier: Apache-2.0
use super::bind;
use cadmpeg_ir::features::operation_settings::BooleanOp;
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::topology::{Body, BodyKind};
use cadmpeg_ir::{
    design::ids::FeatureId,
    features::{Feature, FeatureDefinition, FeatureOperation, LoftGuidance},
};
use std::collections::HashMap;

fn body_id(id: &str) -> BodyId {
    BodyId::mint(id).expect("identity grammar")
}

fn body(id: &str, kind: BodyKind) -> Body {
    Body {
        id: body_id(id),
        kind,
        transform: None,
        name: None,
        color: None,
        visible: None,
        unstated: None,
    }
}

fn loft(id: &str, op: BooleanOp, outputs: &[&str]) -> Feature {
    Feature {
        product_definition: None,
        id: FeatureId::mint(id).expect("identity grammar"),
        ordinal: 0,
        name: None,
        suppressed: None,
        dependencies: Default::default(),
        source_properties: Default::default(),
        source_tag: None,
        source_text: None,
        source_content: Default::default(),
        evaluation: cadmpeg_ir::features::evaluation::FeatureEvaluation::new(
            FeatureDefinition::Operation(FeatureOperation::Loft {
                sections: Vec::new(),
                guidance: LoftGuidance::Guides(Vec::new()),
                op,
                closed: false,
                solid: true,
                ruled: false,
                linearize: false,
                max_degree: None,
                allow_multi_profile_faces: None,
            }),
            cadmpeg_ir::members::DistinctMembers::try_from(
                outputs.iter().map(|id| body_id(id)).collect::<Vec<_>>(),
            )
            .unwrap(),
        ),
        native_ref: None,
    }
}

#[test]
fn new_body_loft_with_only_sheet_final_outputs_is_a_surface_loft() {
    let bodies = [
        body("test:model:body#sheet", BodyKind::Sheet),
        body("test:model:body#solid", BodyKind::Solid),
    ];
    let sheet = "test:model:body#sheet";
    let solid = "test:model:body#solid";
    let mut features = [
        loft("synthetic:test:id#sheet-loft", BooleanOp::NewBody, &[sheet]),
        loft("synthetic:test:id#solid-loft", BooleanOp::NewBody, &[solid]),
        loft(
            "synthetic:test:id#mixed-loft",
            BooleanOp::NewBody,
            &[sheet, solid],
        ),
        loft("synthetic:test:id#empty-loft", BooleanOp::NewBody, &[]),
        loft("synthetic:test:id#join-loft", BooleanOp::Join, &[sheet]),
    ];

    bind(&mut features, &HashMap::new(), &bodies);

    let solids = features
        .each_ref()
        .map(|feature| match feature.evaluation.definition() {
            FeatureDefinition::Operation(FeatureOperation::Loft { solid, .. }) => *solid,
            _ => unreachable!(),
        });
    assert_eq!(solids, [false, true, true, true, true]);
}

#[test]
fn result_state_kinds_take_precedence_over_the_final_model() {
    let bodies = [
        body("test:model:body#sheet", BodyKind::Sheet),
        body("test:model:body#solid", BodyKind::Solid),
    ];
    let mut features = [
        loft(
            "synthetic:test:id#thickened-loft",
            BooleanOp::NewBody,
            &["test:model:body#solid"],
        ),
        loft(
            "synthetic:test:id#unstitched-loft",
            BooleanOp::NewBody,
            &["test:model:body#sheet"],
        ),
    ];
    let result_kinds = HashMap::from([
        (features[0].id.clone(), vec![BodyKind::Sheet]),
        (features[1].id.clone(), vec![BodyKind::Solid]),
    ]);

    bind(&mut features, &result_kinds, &bodies);

    let solids = features
        .each_ref()
        .map(|feature| match feature.evaluation.definition() {
            FeatureDefinition::Operation(FeatureOperation::Loft { solid, .. }) => *solid,
            _ => unreachable!(),
        });
    assert_eq!(solids, [false, true]);
}
