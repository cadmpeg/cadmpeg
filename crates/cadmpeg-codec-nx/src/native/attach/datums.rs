// SPDX-License-Identifier: Apache-2.0
//! The entities that the datums of a feature history are constructed from.

use std::collections::BTreeMap;

use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::report::loss::LossNote;

use super::model_projection::DatumSource;
use super::{picked_face, Earlier};
use crate::loss::NxLossCode;
use crate::native::operation::{ConstructedDatum, DatumKind, Definition, PickedEdge, PickedFace};
use crate::om::datum_definitions::{states_inputs, DatumGap, DatumNames, DatumSense, DatumTarget};
use crate::om::edge_picks::{EdgeName, FaceName};

/// The features before a datum, for the operations of its history.
pub(super) struct EarlierNames<'a> {
    pub(super) features: &'a BTreeMap<u64, FeatureId>,
    pub(super) operations: &'a [Option<u64>],
    pub(super) earlier: Earlier<'a>,
}

impl DatumNames for EarlierNames<'_> {
    type Face = PickedFace;
    type Edge = PickedEdge;
    type Operation = FeatureId;

    fn face(&self, name: FaceName) -> Option<PickedFace> {
        picked_face(&self.operation(name.operation)?, name.label, self.earlier)
    }

    fn edge(&self, name: EdgeName) -> Option<PickedEdge> {
        let [first, second] = name.faces;
        Some(PickedEdge {
            faces: [self.face(first)?, self.face(second)?],
            number: u32::from(name.number),
        })
    }

    fn operation(&self, place: usize) -> Option<FeatureId> {
        let feature = self.features.get(&(*self.operations.get(place)?)?)?;
        Some(self.earlier.operation(feature)?.id.clone())
    }
}

/// What the datums of a part leave unread, by the label and the reason.
#[derive(Default)]
pub(super) struct DatumGaps(Vec<(String, DatumGap)>);

impl DatumGaps {
    fn add(&mut self, label: &str, gap: DatumGap) {
        self.0.push((label.to_owned(), gap));
    }

    pub(super) fn charge(mut self, losses: &mut Vec<LossNote>) {
        if self.0.is_empty() {
            return;
        }
        self.0.sort();
        let gaps = self
            .0
            .chunk_by(|first, second| first == second)
            .filter_map(|same| {
                let (label, gap) = same.first()?;
                Some(format!("{label} ({}): {gap}", same.len()))
            })
            .collect::<Vec<_>>()
            .join("; ");
        losses.push(NxLossCode::FeatureDatumInputUnread.note(format!(
            "The decoder does not read what these NX datums state. {gaps}."
        )));
    }
}

/// Adds to a datum the inputs that `source` states, where they name features
/// of `earlier`.
pub(super) fn constructed(
    definition: Definition,
    label: &str,
    source: Option<&DatumSource>,
    features: &BTreeMap<u64, FeatureId>,
    earlier: Earlier<'_>,
    gaps: &mut DatumGaps,
) -> Definition {
    let Definition::Datum(kind) = &definition else {
        return definition;
    };
    let Some(source) = source else {
        if states_inputs(label) {
            gaps.add(label, DatumGap::Declarations);
        }
        return definition;
    };
    let construction = match source.definition.clone() {
        Ok(construction) => construction.named(&EarlierNames {
            features,
            operations: &source.operations,
            earlier,
        }),
        Err(gap) => {
            gaps.add(label, gap);
            return definition;
        }
    };
    let unresolved = matches!(
        kind,
        DatumKind::Plane(None) | DatumKind::CoordinateSystem(None)
    );
    // Only its value states a fixed datum.
    if construction.inputs.is_empty() && unresolved {
        gaps.add(label, DatumGap::Form);
        return definition;
    }
    for input in &construction.inputs {
        match &input.target {
            Err(gap) => gaps.add(label, gap.clone()),
            Ok(DatumTarget::PointOnEdge { .. }) => gaps.add(label, DatumGap::EdgeParameter),
            Ok(_) if input.sense == DatumSense::Unread => gaps.add(label, DatumGap::EdgeSense),
            Ok(_) => {}
        }
    }
    for gap in construction.gaps {
        gaps.add(label, gap);
    }
    Definition::ConstructedDatum(Box::new(ConstructedDatum {
        kind: kind.clone(),
        inputs: construction.inputs,
    }))
}

#[cfg(test)]
mod tests;
