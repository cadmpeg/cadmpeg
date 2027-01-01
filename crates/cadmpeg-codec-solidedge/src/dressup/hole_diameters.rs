// SPDX-License-Identifier: Apache-2.0
//! The diameter dimensions that the bore diameter of a hole step states
//! (`docs/formats/solidedge.md` §5.5).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::dressup::HoleShape;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::loss::LossNote;

use crate::extents::slot;
use crate::feature_list::{feature_id, feature_indices, part_functions, Listed};
use crate::psm::{Cluster, TypeTable};
use crate::sketches::{profile_members, relations_unread, HoleDiameter, PROFILE_AFTER_NAME_SHORT};
use crate::slots::DIMENSION_CLASS;
use crate::units::MM_PER_M;

struct Step {
    members: BTreeSet<u32>,
    /// The bore diameter that the step states, in metres.
    bore: Option<f64>,
}

fn stated_bore(ir: &CadIr, operation: &FeatureOperation) -> Option<f64> {
    let FeatureOperation::Hole(hole) = operation else {
        return None;
    };
    let HoleShape::Bore(bore) = &hole.shape else {
        return None;
    };
    let diameter = ir.dimension_value(bore.diameter.as_ref()?).ok()??;
    Some(diameter.get() / MM_PER_M)
}

/// Adds `sketch.relations-unread` for each of the `dimensions` that no hole step
/// states. The hole steps of `ir` are read.
pub(crate) fn charge_unstated(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    listed: &[Listed],
    dimensions: &[HoleDiameter],
    ir: &CadIr,
    losses: &mut Vec<LossNote>,
) {
    if dimensions.is_empty() {
        return;
    }
    let features = feature_indices(&ir.design.features);
    let holes = part_functions(cluster, types, listed, |function| {
        function == "JMHoleFunction"
    });
    let steps: Vec<Step> = holes
        .filter_map(|(id, _, object, end)| {
            let profile = slot(&object, end, PROFILE_AFTER_NAME_SHORT).ok()?;
            let members = profile_members(cluster, types, profile)?;
            let feature = features
                .get(&feature_id(id))
                .and_then(|&index| ir.design.features.get(index));
            Some(Step {
                members: members.into_iter().collect(),
                bore: feature.and_then(|feature| stated_bore(ir, &feature.definition.operation)),
            })
        })
        .collect();
    let mut unread = BTreeMap::<&'static str, Vec<u32>>::new();
    for dimension in dimensions {
        let bores: Vec<Option<f64>> = steps
            .iter()
            .filter(|step| step.members.contains(&dimension.hole))
            .map(|step| step.bore)
            .collect();
        if let Some(reason) = dimension.unread_reason(&bores) {
            unread.entry(reason).or_default().push(dimension.member);
        }
    }
    losses.extend(
        unread
            .into_iter()
            .map(|(reason, members)| relations_unread(DIMENSION_CLASS, reason, members.len())),
    );
}
