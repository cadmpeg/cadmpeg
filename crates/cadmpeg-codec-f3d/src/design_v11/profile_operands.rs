// SPDX-License-Identifier: Apache-2.0
//! The losses of the sketch-profile operands whose selection record gives no
//! region (§3.1).

use std::collections::BTreeSet;

use super::body::Source;
use crate::ids::native_stream;
use crate::loss::F3dLossCode;
use crate::records::feature::scope::DesignScopePayload;
use crate::records::feature::swept_selection::DesignSelectedProfile;

/// Charges each operand of the feature that names a Sketch text without a
/// neutral entity, and each operand whose unread selection record leaves the
/// whole Sketch as the profile.
pub(super) fn charge(source: &mut Source<'_>) {
    let (scope, read) = (source.scope, source.read);
    let Some(stream) = native_stream(&scope.id) else {
        return;
    };
    let shown = scope
        .swept_selection
        .as_ref()
        .and_then(|selected| selected.profile.as_ref());
    if shown.is_some_and(|profile| !matches!(profile, DesignSelectedProfile::Sketch(_))) {
        return;
    }
    // The profile of a swept scope without a shown one has its own charge.
    let swept = shown.is_none()
        && matches!(
            scope.payload(),
            DesignScopePayload::Extrude(_) | DesignScopePayload::Revolve(_)
        );
    let mut charged = BTreeSet::new();
    for operand in read.profile_operands(scope) {
        let Some(sketch) = read.profile_sketch(stream, operand) else {
            continue;
        };
        if !charged.insert(operand.record_index) {
            continue;
        }
        if let Some((record, Err(reason))) = operand
            .text_record_index
            .zip(read.profile_text(stream, operand))
        {
            source.assume(
                F3dLossCode::FeatureProfileRegionUnresolved,
                format_args!(
                    "its profile stays a native pick within Sketch {sketch}: it names Sketch text record {record}, {reason}"
                ),
            );
        } else if operand.selection_unread && !swept {
            source.assume(
                F3dLossCode::FeatureProfileWholeSketchAssumed,
                format_args!(
                    "the profile operand at record {} is assumed to select the whole Sketch {sketch}, because its selection record is not read (DR-780)",
                    operand.record_index
                ),
            );
        }
    }
}

#[cfg(test)]
mod tests;
