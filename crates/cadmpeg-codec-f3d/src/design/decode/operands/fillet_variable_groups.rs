// SPDX-License-Identifier: Apache-2.0
//! Assign ordered variable-radius parameter runs to Fillet groups.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::fillets::{push_fillet_radius_group, radius_law_of};
use cadmpeg_f3d_native::records::parameters::DesignParameter;
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup;
use cadmpeg_f3d_native::records::topology::fillet::{
    DesignFilletRadiusGroup, DesignFilletRadiusLaw,
};

pub(super) fn assign(
    stream: &str,
    groups: &[&DesignConstructionOperandGroup],
    parameters: &[(u32, &DesignParameter)],
) -> Option<Vec<DesignFilletRadiusGroup>> {
    let weighted = parameters.first()?.1.source_kind() == "TangencyWeight";
    let first_kind = if weighted {
        "TangencyWeight"
    } else {
        "StartRadius"
    };
    let starts = parameters
        .iter()
        .enumerate()
        .filter_map(|(index, (_, parameter))| {
            (parameter.source_kind() == first_kind).then_some(index)
        })
        .collect::<Vec<_>>();
    if starts.len() != groups.len() || starts.first() != Some(&0) {
        return None;
    }
    let mut out = Vec::new();
    for (ordinal, group) in groups.iter().enumerate() {
        let end = ordinal
            .checked_add(1_usize)
            .and_then(|next| starts.get(next))
            .copied()
            .unwrap_or(parameters.len());
        let run = parameters.get(*starts.get(ordinal)?..end)?;
        let Some((law @ DesignFilletRadiusLaw::Variable { .. }, weight)) = radius_law_of(run)
        else {
            return None;
        };
        push_fillet_radius_group(
            &mut out,
            stream,
            u32::try_from(ordinal).ok()?,
            group,
            law,
            weight,
        );
    }
    Some(out)
}
