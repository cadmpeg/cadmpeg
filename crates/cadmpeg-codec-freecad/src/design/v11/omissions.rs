// SPDX-License-Identifier: Apache-2.0
//! Facts read from a document that its design state does not state.

use std::collections::HashSet;

use cadmpeg_ir::design::outputs::unstated_outputs;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::loss::LossNote;

use crate::design::feature::ReadFeature;
use crate::loss::FreecadLossCode;

/// Charge the read output bodies that the design does not state.
pub(crate) fn charge(ir: &CadIr, features: &[ReadFeature], losses: &mut Vec<LossNote>) {
    let stated = ir.design.stated_outputs();
    let designed = ir
        .design
        .features
        .iter()
        .map(|feature| &feature.id)
        .collect::<HashSet<_>>();
    let unfolds = super::unfolds::derived(&ir.design.features);
    let available = ir
        .geometry
        .bodies
        .iter()
        .map(|body| &body.id)
        .collect::<HashSet<_>>();
    for read in features {
        if !designed.contains(&read.id) {
            continue;
        }
        let holder = unfolds
            .get(read.object.as_str())
            .copied()
            .unwrap_or(&read.id);
        let missing = read
            .outputs
            .iter()
            .filter(|body| available.contains(body) && !stated.contains(&(*body, holder)));
        losses.extend(
            unstated_outputs(&read.id, missing)
                .map(|text| FreecadLossCode::FeatureOutputNotStated.note(text)),
        );
    }
}
