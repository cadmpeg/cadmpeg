// SPDX-License-Identifier: Apache-2.0
//! What became of each feature of a design in a written file, as the export
//! report states it (docs/architecture.md, Writer boundary).

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;

use cadmpeg_ir::design::feature::Feature;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::export::{
    FeatureLowering, FreezeBoundary, LoweringOutcome, LoweringReport,
};

/// Stored geometry that a file holds in place of features.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FreezeCut {
    /// The names of the target features that hold the geometry.
    pub targets: Vec<NonBlankString>,
    /// The feature that has no editable form in the file.
    pub trigger: FeatureId,
    /// The features whose result the geometry is, in timeline order.
    pub frozen: Vec<FeatureId>,
    /// The features of the timeline that build on the geometry.
    pub downstream: Vec<FeatureId>,
}

/// The lowering report of a write of `ir`. `timeline` gives each feature the
/// writer considered, as the written state has it, with the names of the
/// target features it became, or `None` where the file holds no editable form
/// of it. A feature that a cut holds is frozen, and one that the writer did
/// not consider is left out. A cut that holds no feature is no boundary.
///
/// # Errors
///
/// Returns [`CodecError::Malformed`] where `ir` has a boundary and a record
/// of its design has no wire form.
pub fn lowering_report<'a>(
    ir: &'a CadIr,
    timeline: impl IntoIterator<Item = (&'a Feature, Option<Vec<NonBlankString>>)>,
    cuts: impl IntoIterator<Item = FreezeCut>,
) -> Result<LoweringReport, CodecError> {
    let cuts = cuts
        .into_iter()
        .filter(|cut| !cut.frozen.is_empty())
        .collect::<Vec<_>>();
    let holders = cuts
        .iter()
        .flat_map(|cut| cut.frozen.iter().map(move |id| (id, &cut.targets)))
        .collect::<BTreeMap<_, _>>();
    let mut considered = BTreeSet::new();
    let mut editable = BTreeSet::new();
    let mut features = Vec::with_capacity(ir.design.features.len());
    for (feature, targets) in timeline {
        let (outcome, targets) = match (holders.get(&feature.id), targets) {
            (Some(holder), _) => (LoweringOutcome::Frozen, (*holder).clone()),
            (None, Some(targets)) => {
                editable.insert(feature.id.clone());
                (LoweringOutcome::Editable, targets)
            }
            (None, None) => (LoweringOutcome::Omitted, Vec::new()),
        };
        considered.insert(&feature.id);
        features.push(FeatureLowering::for_feature(feature, outcome, targets));
    }
    features.extend(
        ir.design
            .features
            .iter()
            .filter(|feature| !considered.contains(&feature.id))
            .map(|feature| {
                FeatureLowering::for_feature(feature, LoweringOutcome::Omitted, Vec::new())
            }),
    );
    if cuts.is_empty() {
        return Ok(LoweringReport {
            features,
            freeze_boundaries: Vec::new(),
        });
    }
    let dependencies = ir
        .design_dependencies()
        .map_err(|error| CodecError::malformed(format_args!("design dependencies: {error}")))?;
    let freeze_boundaries = cuts
        .into_iter()
        .map(|cut| {
            let severed = dependencies.named_outside(&cut.frozen, &editable);
            FreezeBoundary {
                boundary_targets: cut.targets,
                trigger_feature: cut.trigger,
                frozen_features: cut.frozen,
                severed_parameters: severed.parameters.into_iter().collect(),
                severed_features: severed.features.into_iter().collect(),
                live_downstream_features: cut
                    .downstream
                    .into_iter()
                    .filter(|feature| editable.contains(feature))
                    .collect(),
            }
        })
        .collect();
    Ok(LoweringReport {
        features,
        freeze_boundaries,
    })
}

#[cfg(test)]
mod tests;
