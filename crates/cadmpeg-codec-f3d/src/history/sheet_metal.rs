// SPDX-License-Identifier: Apache-2.0
//! The sheet-metal facts that only the faces of a feature's state show.

use super::{edge_flange, hem_gap_forms};
use crate::history_records::states::{
    effective_scope_previous_history_state_id, histories_of_scope,
};
use crate::history_records::AsmHistory;
use crate::ids::native_stream;
use crate::records::feature::scope::{DesignParameterScope, DesignScopePayloadMut};
use crate::records::feature::sheet_metal::edge::DesignEdgeFlangeScope;
use crate::records::feature::sheet_metal::{DesignEdgeFlangeOperation, DesignHemOperation};
use crate::records::sheet_metal_settings::DesignSheetMetalSettings;
use crate::records::topology::edge_identity::DesignEdgeOperand;
use std::collections::HashMap;

/// Give each corner flange its inside bend radius, and each gap-and-length hem
/// that stores no form the form that its bends show.
pub(crate) fn bind(
    scopes: &mut [DesignParameterScope],
    edges: &[DesignEdgeOperand],
    settings: &[DesignSheetMetalSettings],
    histories: &[AsmHistory],
    scope_histories: &HashMap<String, String>,
) {
    for scope in scopes {
        let histories = histories_of_scope(&scope.id, scope_histories, histories);
        let radius = scope
            .edge_flange_operation()
            .and_then(|operation| radius(scope, operation, edges, settings, histories));
        let form = scope
            .hem_operation()
            .filter(|operation| operation.takes_gap_form())
            .and_then(|operation| form(scope, operation, edges, histories));
        match scope.payload_mut() {
            DesignScopePayloadMut::EdgeFlange(DesignEdgeFlangeScope::Legacy(operation)) => {
                operation.resolved_bend_radius = radius;
            }
            DesignScopePayloadMut::Hem(Some(operation)) => operation.gap_form = form,
            _ => {}
        }
    }
}

fn edge_operand<'a>(
    scope: &DesignParameterScope,
    record: u32,
    edges: &'a [DesignEdgeOperand],
) -> Option<&'a DesignEdgeOperand> {
    unique(edges.iter().filter(|operand| {
        native_stream(&operand.id) == native_stream(&scope.id)
            && operand.scope_record_index == scope.record_index
            && operand.record_index() == record
    }))
}

/// The rule thickness in millimetres of a scope whose settings set no mask bit
/// and do not override the bend radius.
fn inherited_thickness(
    scope: &DesignParameterScope,
    record: u32,
    settings: &[DesignSheetMetalSettings],
) -> Option<f64> {
    let settings = unique(settings.iter().filter(|settings| {
        native_stream(settings.id()) == native_stream(&scope.id)
            && settings.record_index == u64::from(record)
            && settings.owner_record_index == u64::from(scope.record_index)
    }))
    .filter(|settings| settings.mask == 0 && !settings.overrides_bend_radius())?;
    Some(settings.rule_thickness?.get() * 10.0)
}

fn radius(
    scope: &DesignParameterScope,
    operation: &DesignEdgeFlangeOperation,
    edges: &[DesignEdgeOperand],
    settings: &[DesignSheetMetalSettings],
    histories: &[AsmHistory],
) -> Option<cadmpeg_ir::scalar::PositiveLength> {
    if !matches!(scope.class_tag.as_str(), "361" | "362") {
        return None;
    }
    let thickness = inherited_thickness(scope, operation.settings_record_index, settings)?;
    let mut selected = operation.selection.shape().edges();
    let slots = [selected.next()?, selected.next()?]
        .map(|edge| edge_operand(scope, edge.operand_record_index(), edges)?.resolved_edge_slot);
    if selected.next().is_some() {
        return None;
    }
    edge_flange::inside_radius_for_scope(scope, [slots[0]?, slots[1]?], thickness, histories)
}

fn form(
    scope: &DesignParameterScope,
    operation: &DesignHemOperation,
    edges: &[DesignEdgeOperand],
    histories: &[AsmHistory],
) -> Option<crate::records::feature::sheet_metal::DesignHemGapForm> {
    let operand = edge_operand(scope, operation.edge_operand_record_index(), edges)?;
    let slot = crate::design::edge_resolve::resolved_hem_edge_slot(
        operand,
        effective_scope_previous_history_state_id(scope, histories),
    )?;
    hem_gap_forms::hem_gap_length_form_for_scope(scope, slot, histories)
}

fn unique<T>(mut values: impl Iterator<Item = T>) -> Option<T> {
    let value = values.next()?;
    values.next().is_none().then_some(value)
}

#[cfg(test)]
mod tests;
