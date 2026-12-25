// SPDX-License-Identifier: Apache-2.0
//! A work point at a vertex that a recipe names, after the features before it.

use super::history::{authored_timeline, set_history_state};
use crate::history_records::AsmHistory;
use crate::records::feature::scope::{
    DesignFeatureKind, DesignParameterScope, DesignScopePayloadMut,
};
use crate::records::feature::work_geometry::{
    DesignVertexRecipe, DesignWorkPointConstruction, DesignWorkPointInput,
    DesignWorkPointInputCarrier, DesignWorkPointRule, DesignWorkPointRuleForm,
};
use cadmpeg_ir::report::loss::LossNote;
use std::collections::HashMap;

/// A standard recipe prefix of three operands, each with one of `tokens` and
/// `design_reference`.
pub(crate) fn three_name_prefix(tokens: [&str; 3], design_reference: u32) -> Vec<u8> {
    let mut bytes = vec![0; 10];
    let words = |bytes: &mut Vec<u8>, words: &[u32]| {
        for word in words {
            bytes.extend_from_slice(&word.to_le_bytes());
        }
    };
    words(&mut bytes, &[1, 3, 3]);
    for token in tokens {
        words(&mut bytes, &[1, u32::try_from(token.len()).unwrap()]);
        bytes.extend_from_slice(token.as_bytes());
        words(&mut bytes, &[0, 1, design_reference, 0]);
    }
    words(&mut bytes, &[0]);
    bytes
}

/// A work point of `stream` at (40, 30, 0) mm whose vertex `recipe` names,
/// with its histories bound, and the losses of the binding. `before` gives the
/// state that each feature before it leaves, and the history that the feature
/// is bound to.
pub(crate) fn bound_work_point(
    stream: &str,
    recipe: DesignVertexRecipe,
    before: &[(i64, Option<&str>)],
    histories: &[AsmHistory],
) -> (DesignParameterScope, Vec<LossNote>) {
    let scope = |record: u32, kind| {
        let id = format!("{stream}:design-parameter-scope#{record}");
        DesignParameterScope::empty(&id, kind, record)
    };
    let mut scope_histories = HashMap::new();
    let mut scopes = Vec::new();
    for (record, &(state_id, history)) in (1..).zip(before) {
        let mut feature = scope(record, DesignFeatureKind::Extrude);
        set_history_state(&mut feature, state_id);
        if let Some(history) = history {
            scope_histories.insert(feature.id.clone(), history.to_owned());
        }
        scopes.push(feature);
    }
    let mut work_point = scope(90, DesignFeatureKind::WorkPoint);
    let input = DesignWorkPointInput::try_new(
        recipe.record_index(),
        0,
        Some(Box::new(DesignWorkPointInputCarrier::VertexRecipe {
            recipe,
        })),
    );
    if let DesignScopePayloadMut::WorkPoint(slot) = work_point.payload_mut() {
        *slot = Some(DesignWorkPointConstruction {
            point_record_index: 91,
            point_record_byte_offset: 0,
            position: super::reals([4.0, 3.0, 0.0]),
            position_offset: 0,
            rule: DesignWorkPointRule::try_from(DesignWorkPointRuleForm::Vertex {
                input: input.unwrap(),
            })
            .unwrap(),
            reference_type_offset: 0,
        });
    }
    scopes.push(work_point);
    let records = scopes
        .iter()
        .map(|scope| u64::from(scope.record_index))
        .collect::<Vec<_>>();
    let losses = crate::history::vertex_recipes::bind_vertex_recipe_history(
        &mut scopes,
        &[authored_timeline(stream, &records)],
        histories,
        &scope_histories,
    )
    .unwrap();
    (scopes.pop().unwrap(), losses)
}

/// The recipe of the vertex that places `work_point`.
pub(crate) fn placing_recipe(work_point: &DesignParameterScope) -> &DesignVertexRecipe {
    let [input] = work_point.work_point_construction().unwrap().rule.inputs() else {
        panic!("a work point at a vertex has one input")
    };
    let Some(DesignWorkPointInputCarrier::VertexRecipe { recipe }) = input.carrier() else {
        panic!("the input carries a vertex recipe")
    };
    recipe
}

/// The state and the vertex slot that `recipe` resolves to.
pub(crate) fn resolved(recipe: &DesignVertexRecipe) -> Option<(i64, i64)> {
    let resolution = recipe.resolution?;
    Some((resolution.state_id, resolution.vertex_slot()))
}
