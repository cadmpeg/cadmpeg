// SPDX-License-Identifier: Apache-2.0
//! What the operands of an extrude refer to among the features before it.

use std::collections::BTreeMap;

use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::design::ops::swept::ExtrudeDirection;
use cadmpeg_ir::report::loss::LossNote;

use super::datums::EarlierNames;
use super::model_projection::ExtrudeSource;
use crate::loss::NxLossCode;
use crate::native::operation::Extrude;
use crate::om::datum_definitions::extrudes::ExtrudeGap;
use crate::om::datum_definitions::{DatumGap, DatumNames};
use crate::om::model_objects::ResolvedSketch;

/// What the extrudes of a part leave open.
#[derive(Default)]
pub(super) struct ExtrudeLosses {
    /// The gaps of each extrude, each once.
    gaps: Vec<ExtrudeGap>,
    /// For each extrude, whether its direction has a rule behind a version
    /// object.
    versions: Vec<bool>,
}

impl ExtrudeLosses {
    fn add(&mut self, mut gaps: Vec<ExtrudeGap>) {
        gaps.sort();
        gaps.dedup();
        self.gaps.extend(gaps);
    }

    pub(super) fn charge(mut self, losses: &mut Vec<LossNote>) {
        if !self.gaps.is_empty() {
            self.gaps.sort();
            let gaps = self
                .gaps
                .chunk_by(|first, second| first == second)
                .filter_map(|same| Some(format!("{} ({})", same.first()?, same.len())))
                .collect::<Vec<_>>()
                .join("; ");
            losses.push(NxLossCode::FeatureExtrudeOperandUnread.note(format!(
                "The decoder does not read all that these NX extrudes state: {gaps}."
            )));
        }
        let versions = self.versions.iter().filter(|passes| **passes).count();
        if versions != 0 {
            losses.push(NxLossCode::FeatureVersionObjectAssumed.note(format!(
                "The rule of the direction of {versions} NX extrude(s) holds a version object whose \
                 fields are not known. The decoder does not read this object. It assumes the one \
                 length with which the fields behind it end with the record."
            )));
        }
    }
}

/// Adds to `extrude` what `source` states, where it names features of the
/// history before the extrude.
pub(super) fn add_operands(
    extrude: &mut Extrude,
    source: Option<&ExtrudeSource>,
    names: &EarlierNames<'_>,
    sketch_ids: &BTreeMap<u64, SketchId>,
    sketches: &BTreeMap<u64, ResolvedSketch>,
    losses: &mut ExtrudeLosses,
) {
    let Some(source) = source else {
        losses.add(vec![ExtrudeGap::Parameters(DatumGap::Declarations)]);
        return;
    };
    let unread = || ExtrudeGap::Direction(DatumGap::Feature);
    let sketch = |operation: usize, against: bool| {
        names.operation(operation).ok_or_else(unread)?;
        let label = names.operations.get(operation).copied().flatten();
        let label = label.ok_or_else(unread)?;
        let id = sketch_ids.get(&label).ok_or_else(unread)?;
        let plane = &sketches.get(&label).ok_or_else(unread)?.plane;
        let direction = extrude.direction.ok_or_else(unread)?;
        if ExtrudeDirection::reversal_against_normal(direction, plane.z_axis) == Some(against) {
            Ok(id.clone())
        } else {
            Err(ExtrudeGap::Contradiction)
        }
    };
    let operands = source.operands.clone().named(names, sketch);
    losses.versions.push(operands.passes_version);
    extrude.operands_read = operands.gaps.is_empty();
    // A result that no wall is stated for would be a solid of the profile.
    if operands
        .gaps
        .iter()
        .any(|gap| matches!(gap, ExtrudeGap::Wall(_)))
    {
        extrude.form = None;
    }
    extrude.source = operands.direction;
    extrude.until = operands.until;
    extrude.wall = operands.wall;
    extrude.taper = operands.taper;
    losses.add(operands.gaps);
}

#[cfg(test)]
mod tests;
