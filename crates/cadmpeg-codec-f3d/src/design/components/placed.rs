// SPDX-License-Identifier: Apache-2.0
//! The occurrences that component inserts, pastes and derived instances
//! place, joined from their stored records, and their arena copy.

use std::collections::BTreeSet;

use cadmpeg_ir::features::selections::InsertedComponents;
use cadmpeg_ir::features::{Feature, FeatureDefinition, FeatureOperation};
use cadmpeg_ir::ids::OccurrenceId;
use cadmpeg_ir::products::Occurrence;
use cadmpeg_ir::report::loss::LossNote;

use super::paths::LocalOccurrencePaths;
use crate::loss::F3dLossCode;
use crate::records::feature::assembly_features::{
    DesignComponentOccurrence, DesignCopyPasteComponentOperation,
    DesignDerivedInstanceConstruction, DesignPlacedOccurrences,
};
use crate::records::feature::occurrence_transfer::{
    DesignOccurrenceTransfer, DesignOccurrenceTransferSource,
};
use crate::records::feature::patterns::{
    DesignRectangularPatternConstruction, DesignRectangularPatternInstances,
};
use crate::records::feature::scope::{DesignParameterScope, DesignScopePayload};
use crate::records::sketch_placement::SketchPlacementMatrix;
use crate::records::xref::XrefReference;

/// The records and projected occurrences that the joins read.
pub(crate) struct Sources<'a> {
    pub(crate) references: &'a [XrefReference],
    pub(crate) paths: &'a LocalOccurrencePaths,
    pub(crate) carriers: &'a [DesignComponentOccurrence],
    pub(crate) occurrences: &'a [Occurrence],
}

impl Sources<'_> {
    fn projected(&self, id: &OccurrenceId) -> bool {
        self.occurrences
            .iter()
            .any(|occurrence| &occurrence.id == id)
    }
}

/// Join the occurrences that each scope of one of `features` places.
pub(crate) fn read(
    scopes: &mut [DesignParameterScope],
    features: &[Feature],
    sources: &Sources<'_>,
) -> Vec<LossNote> {
    let held = features
        .iter()
        .filter_map(|feature| feature.native_ref.as_deref())
        .collect::<BTreeSet<_>>();
    let mut losses = Vec::new();
    for scope in scopes {
        if !held.contains(scope.id.as_str()) {
            continue;
        }
        let placed = match scope.payload() {
            DesignScopePayload::ComponentInsert(_) => inserted(scope, sources, &mut losses),
            DesignScopePayload::DerivedInstance(stored) => {
                Some(derived(scope, stored.as_ref(), sources, &mut losses))
            }
            DesignScopePayload::CopyPaste(Some(operation)) => {
                copied(scope, operation, sources, &mut losses)
            }
            DesignScopePayload::CopyPaste(None) => scope
                .occurrence_transfer
                .as_ref()
                .filter(|_| scope.occurrence_transfer_intent.is_none())
                .and_then(|transfer| transferred(scope, transfer, sources)),
            DesignScopePayload::RPattern(Some(stored))
            | DesignScopePayload::RectangularPattern(Some(stored)) => {
                patterned(scope, stored, sources)
            }
            _ => None,
        };
        scope.placed_occurrences = placed;
    }
    losses
}

/// The occurrence of a Component Insert: the one that its container reference
/// expands to, else the one that its own placement projects.
fn inserted(
    scope: &DesignParameterScope,
    sources: &Sources<'_>,
    losses: &mut Vec<LossNote>,
) -> Option<DesignPlacedOccurrences> {
    let construction = scope.component_insert_construction();
    let stream = crate::ids::native_stream(&scope.id).unwrap_or(crate::ids::DEFAULT_STREAM);
    let reference = construction.and_then(|construction| {
        crate::xref::component_insert_reference(sources.references, stream, construction)
    });
    if let Some(reference) = reference {
        if let Some(occurrence) = crate::xref::unique_occurrence(reference, sources.occurrences) {
            return Some(DesignPlacedOccurrences::joined(occurrence.id.clone()));
        }
        losses.push(
            F3dLossCode::FeatureOccurrencePathUnresolved
                .note("an external component feature has no unique expanded occurrence path"),
        );
    }
    if construction.is_none() && scope.component_insert_placement().is_none() {
        return None;
    }
    let own = crate::ids::neutral_component_insert_occurrence_id(scope);
    let projected = sources.projected(&own);
    if !projected || construction.is_none() {
        losses.push(F3dLossCode::FeatureComponentInsertMembershipAssumed.note(format!(
            "{} is represented as a component insertion with unresolved source membership; each placed scope supplies one unresolved occurrence, with per-scope membership assumed. Its native scope and decoded placement are retained (DR-491).", scope.id
        )));
    }
    Some(if projected {
        DesignPlacedOccurrences::joined(own)
    } else {
        DesignPlacedOccurrences {
            occurrences: Vec::new(),
            unjoined: vec![u64::from(scope.record_index)],
        }
    })
}

/// The occurrences of the sources of a derived instance.
fn derived(
    scope: &DesignParameterScope,
    stored: Option<&DesignDerivedInstanceConstruction>,
    sources: &Sources<'_>,
    losses: &mut Vec<LossNote>,
) -> DesignPlacedOccurrences {
    let stream = crate::ids::native_stream(&scope.id).unwrap_or_default();
    let mut placed = DesignPlacedOccurrences::default();
    for source in stored.map_or(&[][..], |stored| &stored.sources) {
        let occurrence = source
            .relation
            .as_ref()
            .and_then(|relation| relation.carrier.as_ref())
            .map(|carrier| crate::ids::neutral_component_occurrence_id(&carrier.occurrence_guid))
            .and_then(|id| {
                let key = cadmpeg_ir::ids::Identity::from(id.clone())
                    .key()
                    .as_str()
                    .to_ascii_lowercase();
                if sources.paths.ambiguous(stream, &[key]) {
                    None
                } else {
                    sources.paths.resolve_id(stream, &id).or(Some(id))
                }
            })
            .filter(|id| sources.projected(id));
        match occurrence {
            Some(id) if placed.occurrences.contains(&id) => {}
            Some(id) => placed.occurrences.push(id),
            None => placed.unjoined.push(source.reference.target),
        }
    }
    if !placed.complete() {
        let (code, detail) = if stored.is_some() {
            (F3dLossCode::FeatureDerivedInstanceSourcesUnresolved, "has a decoded source table with unresolved component occurrences; known occurrences and all native source/placement fields are retained (DR-469)")
        } else {
            (F3dLossCode::FeatureDerivedInstanceComponentInsertAssumed, "is represented as a component insertion with unresolved source membership and placement; its native scope reference is retained (DR-469)")
        };
        losses.push(code.note(format!("{} {detail}.", scope.id)));
    }
    placed
}

/// The copy that a paste of a local component names.
fn copied(
    scope: &DesignParameterScope,
    operation: &DesignCopyPasteComponentOperation,
    sources: &Sources<'_>,
    losses: &mut Vec<LossNote>,
) -> Option<DesignPlacedOccurrences> {
    let stream = crate::ids::native_stream(&scope.id).unwrap_or(crate::ids::DEFAULT_STREAM);
    let named = crate::ids::neutral_component_occurrence_id(&operation.copied_occurrence_guid);
    let occurrence = sources.paths.expanded(stream, &named);
    if occurrence.is_none() {
        losses.push(
            F3dLossCode::FeatureOccurrencePathUnresolved
                .note("a component feature has no unique expanded occurrence path"),
        );
    }
    occurrence.map(DesignPlacedOccurrences::joined)
}

/// The occurrence of a paste whose record is the copy of an earlier first
/// occurrence of one component, at the placement that the paste stores.
fn transferred(
    scope: &DesignParameterScope,
    transfer: &DesignOccurrenceTransfer,
    sources: &Sources<'_>,
) -> Option<DesignPlacedOccurrences> {
    let DesignOccurrenceTransferSource::Copy { .. } = &transfer.source else {
        return None;
    };
    let stream = crate::ids::native_stream(&scope.id)?;
    let mut carriers = sources
        .carriers
        .iter()
        .filter(|carrier| crate::ids::native_stream(&carrier.id) == Some(stream));
    let mut named = carriers
        .clone()
        .filter(|carrier| carrier.record_index == transfer.occurrence_record_index);
    let (Some(copied), None) = (named.next(), named.next()) else {
        return None;
    };
    let mut projected = sources.occurrences.iter().filter(|occurrence| {
        occurrence
            .native_ref
            .as_ref()
            .map(cadmpeg_ir::ids::Identity::as_str)
            == Some(copied.id.as_str())
    });
    let (Some(output), None) = (projected.next(), projected.next()) else {
        return None;
    };
    let placement = copied
        .transform()
        .map_or(SketchPlacementMatrix::IDENTITY, |frame| frame.value);
    (placement == transfer.target_transform
        && copied.component_record_index == transfer.component_record_index
        && carriers.any(|source| {
            source.byte_offset() < copied.byte_offset()
                && source.occurrence_ordinal() == 1
                && source.component_record_index == copied.component_record_index
        }))
    .then(|| DesignPlacedOccurrences::joined(output.id.clone()))
}

/// The seed and then the generated instances of a component pattern.
fn patterned(
    scope: &DesignParameterScope,
    stored: &DesignRectangularPatternConstruction,
    sources: &Sources<'_>,
) -> Option<DesignPlacedOccurrences> {
    let DesignRectangularPatternInstances::Components {
        seed, generated, ..
    } = stored.instances()?
    else {
        return None;
    };
    let stream = crate::ids::native_stream(&scope.id).unwrap_or(crate::ids::DEFAULT_STREAM);
    let occurrences = std::iter::once(seed)
        .chain(generated)
        .map(|instance| {
            let named = crate::ids::neutral_component_occurrence_id(&instance.occurrence_guid);
            sources
                .paths
                .expanded(stream, &named)
                .filter(|id| sources.projected(id))
        })
        .collect::<Option<_>>()?;
    Some(DesignPlacedOccurrences {
        occurrences,
        unjoined: Vec::new(),
    })
}

/// The arena copy of the occurrences that each scope places.
pub(crate) fn arena(
    features: &mut [Feature],
    scopes: &[DesignParameterScope],
) -> Result<(), cadmpeg_core::CodecError> {
    for scope in scopes {
        let Some(placed) = scope
            .placed_occurrences
            .as_ref()
            .filter(|_| scope.rectangular_pattern_construction().is_none())
        else {
            continue;
        };
        let Some(feature) = features
            .iter_mut()
            .find(|feature| feature.native_ref.as_deref() == Some(scope.id.as_str()))
        else {
            continue;
        };
        let operation = match placed.occurrences.as_slice() {
            [occurrence] if placed.complete() => FeatureOperation::InsertComponent {
                occurrence: occurrence.clone(),
            },
            occurrences => FeatureOperation::InsertComponents {
                components: if placed.complete() {
                    InsertedComponents::resolved(occurrences.to_vec(), scope.id.clone())
                } else if occurrences.is_empty() {
                    InsertedComponents::native(scope.id.clone())
                } else {
                    InsertedComponents::partial(occurrences.to_vec(), scope.id.clone())
                }
                .map_err(cadmpeg_core::CodecError::malformed)?,
            },
        };
        feature
            .evaluation
            .set_definition(FeatureDefinition::Operation(operation));
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests;
