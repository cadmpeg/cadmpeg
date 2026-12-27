// SPDX-License-Identifier: Apache-2.0
//! Role of an owned Design parameter: a sketch dimension or a construction input.

use std::collections::{HashMap, HashSet};

use crate::loss::{named_records::NamedRecords, F3dLossCode};
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::{
    entity_header::DesignFeatureTimeline,
    feature::scope::{DesignFeatureKind, DesignParameterScope},
    parameters::{DesignParameter, DesignParameterKind, DesignParameterOwner},
    sketch_geometry::{SketchText, SketchTextLayout},
    sketch_relations::{SketchPatternDefinition, SketchRelation},
};
use cadmpeg_ir::report::loss::LossNote;

/// The records that decide the role of an owned parameter. The parameter of an
/// owner that a `Sketch` scope names is a dimension, unless a pattern relation
/// or a text of the sketch names the owner as its input. The parameter of every
/// other scope or timeline item is a construction input.
pub(crate) struct ParameterRoles<'a> {
    owners: HashMap<(&'a str, u32), &'a DesignParameterOwner>,
    scopes: HashMap<(&'a str, u32), &'a DesignParameterScope>,
    item_owners: HashSet<(&'a str, u64, u64)>,
    sketch_inputs: HashSet<(&'a str, u32)>,
}

impl<'a> ParameterRoles<'a> {
    pub(crate) fn new(
        owners: &'a [DesignParameterOwner],
        scopes: &'a [DesignParameterScope],
        timelines: &'a [DesignFeatureTimeline],
        relations: &'a [SketchRelation],
        texts: &'a [SketchText],
    ) -> Self {
        let pattern_inputs = relations
            .iter()
            .filter(|relation| {
                matches!(
                    relation.definition.pattern(),
                    Some(
                        SketchPatternDefinition::Circular { .. }
                            | SketchPatternDefinition::Rectangular { .. }
                    )
                )
            })
            .filter_map(|relation| Some((native_stream(&relation.id)?, relation)))
            .flat_map(|(stream, relation)| {
                let inputs = relation.auxiliary_references().values();
                inputs.map(move |owner| (stream, *owner))
            });
        let text_inputs = texts
            .iter()
            .filter_map(|text| match text.layout {
                SketchTextLayout::TextexTag {
                    first_reference,
                    second_reference,
                    ..
                } => Some((
                    native_stream(&text.id)?,
                    [first_reference, second_reference],
                )),
                SketchTextLayout::TxtTag { .. } => None,
            })
            .flat_map(|(stream, inputs)| {
                let inputs = inputs.into_iter().flatten();
                inputs.map(move |owner| (stream, owner))
            });
        Self {
            owners: owners
                .iter()
                .filter_map(|owner| {
                    Some(((native_stream(owner.id())?, owner.record_index()), owner))
                })
                .collect(),
            scopes: scopes
                .iter()
                .filter_map(|scope| Some(((native_stream(&scope.id)?, scope.record_index), scope)))
                .collect(),
            item_owners: super::parameters::item_owners(timelines),
            sketch_inputs: pattern_inputs.chain(text_inputs).collect(),
        }
    }

    fn owner(&self, parameter: &DesignParameter) -> Option<(&'a str, &'a DesignParameterOwner)> {
        let stream = native_stream(&parameter.id)?;
        let (&(stream, _), &owner) = self
            .owners
            .get_key_value(&(stream, parameter.owner_record_index()?))?;
        Some((stream, owner))
    }

    /// Role that the records state, or `None` when no scope and no timeline
    /// item names the owner of the parameter.
    pub(crate) fn stated(&self, parameter: &DesignParameter) -> Option<DesignParameterKind> {
        let (stream, owner) = self.owner(parameter)?;
        let scope = self.scopes.get(&(stream, owner.scope_record_index()));
        let dimension = match scope.filter(|scope| scope.names_owner(owner)) {
            Some(scope) => {
                scope.kind() == DesignFeatureKind::Sketch
                    && !self.sketch_inputs.contains(&(stream, owner.record_index()))
            }
            None if self.item_owners.contains(&(
                stream,
                u64::from(owner.scope_record_index()),
                u64::from(owner.record_index()),
            )) =>
            {
                false
            }
            None => return None,
        };
        Some(if dimension {
            DesignParameterKind::Dimension
        } else {
            DesignParameterKind::Feature
        })
    }

    /// Gives each parameter the role that the records state. A parameter
    /// without one keeps the reading of its `source_kind`, which the note names
    /// when the parameter has an owner or is read as a dimension.
    pub(crate) fn settle(&self, parameters: &mut [DesignParameter]) -> Option<LossNote> {
        let mut assumed = NamedRecords::default();
        for parameter in parameters {
            if let Some(kind) = self.stated(parameter) {
                parameter.set_dimension(kind == DesignParameterKind::Dimension);
            } else if self.owner(parameter).is_some()
                || parameter.kind() == DesignParameterKind::Dimension
            {
                assumed.push(&parameter.id);
            }
        }
        (!assumed.is_empty()).then(|| {
            F3dLossCode::ParameterRoleAssumed.note_records(
                &assumed,
                "parameter(s) have no owner that a scope names; the decoder reads each as a sketch dimension or as a construction input from its source_kind (f3d-open-items.md DR-5171).",
            )
        })
    }
}

#[cfg(test)]
mod tests;
