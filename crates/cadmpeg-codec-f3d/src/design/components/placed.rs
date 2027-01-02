// SPDX-License-Identifier: Apache-2.0
//! The occurrences that component inserts, pastes and derived instances
//! place, joined from their stored records.

use std::collections::HashSet;

use cadmpeg_ir::ids::OccurrenceId;
use cadmpeg_ir::products::Occurrence;
use cadmpeg_ir::report::loss::LossNote;

use super::paths::LocalOccurrencePaths;
use crate::loss::F3dLossCode;
use crate::xref::pose_rows;
use cadmpeg_f3d_native::records::feature::assembly_features::{
    DesignComponentOccurrence, DesignCopyPasteComponentOperation,
    DesignDerivedInstanceConstruction, DesignPlacedOccurrences,
};
use cadmpeg_f3d_native::records::feature::patterns::{
    DesignComponentPatternRun, DesignRectangularPatternConstruction,
    DesignRectangularPatternInstances,
};
use cadmpeg_f3d_native::records::feature::scope::{DesignParameterScope, DesignScopePayload};
use cadmpeg_f3d_native::records::mesh::DesignOccurrenceKey;
use cadmpeg_f3d_native::records::sketch_placement::placements_agree;
use cadmpeg_f3d_native::records::xref::XrefReference;

/// The operand of a paste that its design operation does not state.
const PASTED_PLACEMENT: &str = "the pasted placement";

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

    /// The occurrence that the record `native` places. Each instance of a
    /// component that is placed several times repeats the occurrences in that
    /// component; these copies are one occurrence, and the first stands for it.
    fn placed_by(&self, native: &str) -> Option<&Occurrence> {
        let mut copies = self.occurrences.iter().filter(|occurrence| {
            occurrence
                .native_ref
                .as_ref()
                .map(cadmpeg_ir::ids::Identity::as_str)
                == Some(native)
        });
        let first = copies.next()?;
        let own = crate::tree::identity_segment(&first.id);
        copies
            .all(|copy| {
                copy.prototype == first.prototype && crate::tree::identity_segment(&copy.id) == own
            })
            .then_some(first)
    }

    /// The occurrence of the key `key` in `stream`, also in a component that is
    /// placed several times.
    fn keyed_in(&self, stream: &str, key: &DesignOccurrenceKey) -> Option<OccurrenceId> {
        let named = crate::record_ids::neutral_component_occurrence_id(key);
        self.paths.expanded(stream, &named).or_else(|| {
            let mut carriers = self.carriers.iter().filter(|carrier| {
                cadmpeg_f3d_native::ids::native_stream(&carrier.id) == Some(stream)
                    && carrier
                        .occurrence_guid
                        .as_str()
                        .eq_ignore_ascii_case(key.as_str())
            });
            let carrier = carriers.next()?;
            if carriers.next().is_some() {
                return None;
            }
            Some(self.placed_by(&carrier.id)?.id.clone())
        })
    }
}

pub(crate) fn read(
    scopes: &mut [DesignParameterScope],
    timeline_scopes: &HashSet<String>,
    sources: &Sources<'_>,
) -> Vec<LossNote> {
    let mut losses = Vec::new();
    let mirrored = mirrored_paths(scopes);
    for scope in scopes {
        if !timeline_scopes.contains(&scope.id) {
            continue;
        }
        let placed = match scope.payload() {
            _ if scope.component_pattern.is_some() => scope
                .component_pattern
                .as_ref()
                .and_then(|run| repeated(scope, run, sources)),
            DesignScopePayload::ComponentInsert(_) => inserted(scope, sources, &mut losses),
            DesignScopePayload::DerivedInstance(stored) => {
                let mut placed = derived(scope, stored.as_ref(), sources, &mut losses);
                placed.mirror_seed = stored
                    .as_ref()
                    .and_then(|stored| mirror_seed(scope, stored, &mirrored, sources, &mut losses));
                Some(placed)
            }
            DesignScopePayload::CopyPaste(Some(operation)) => {
                copied(scope, operation, sources, &mut losses)
            }
            DesignScopePayload::CopyPaste(None) => pasted(scope, sources, &mut losses),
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

fn inserted(
    scope: &DesignParameterScope,
    sources: &Sources<'_>,
    losses: &mut Vec<LossNote>,
) -> Option<DesignPlacedOccurrences> {
    let construction = scope.component_insert_construction();
    let reference = match crate::xref::component_insert_scope_reference(sources.references, scope) {
        crate::xref::InsertReferenceMatch::One(reference) => Some(reference),
        crate::xref::InsertReferenceMatch::None => None,
        crate::xref::InsertReferenceMatch::Ambiguous(candidates) => {
            let names = candidates
                .into_iter()
                .map(|candidate| candidate.id.as_str())
                .collect::<crate::loss::named_records::NamedRecords>();
            losses.push(F3dLossCode::FeatureComponentInsertAmbiguous.note(format!(
                "component insert {} matches multiple xref references ({names}): no unresolved occurrence was added",
                scope.id
            )));
            return Some(DesignPlacedOccurrences {
                unjoined: vec![u64::from(scope.record_index)],
                ..DesignPlacedOccurrences::default()
            });
        }
    };
    if let Some(reference) = reference {
        if let Some(occurrence) = sources
            .placed_by(&reference.id)
            .filter(|occurrence| crate::xref::is_document_definition(&occurrence.prototype))
        {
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
    let own = crate::record_ids::neutral_component_insert_occurrence_id(scope);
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
            mirror_seed: None,
        }
    })
}

fn derived(
    scope: &DesignParameterScope,
    stored: Option<&DesignDerivedInstanceConstruction>,
    sources: &Sources<'_>,
    losses: &mut Vec<LossNote>,
) -> DesignPlacedOccurrences {
    let stream = cadmpeg_f3d_native::ids::native_stream(&scope.id).unwrap_or_default();
    let mut placed = DesignPlacedOccurrences::default();
    if stored.is_none() {
        placed.unjoined.extend(
            scope
                .reference_members()
                .values()
                .map(|record| u64::from(*record)),
        );
    }
    for source in stored.map_or(&[][..], |stored| &stored.sources) {
        let occurrence = source
            .relation
            .as_ref()
            .and_then(|relation| relation.carrier.as_ref())
            .and_then(|carrier| keyed(stream, &carrier.occurrence_guid, sources));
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

/// The one projected occurrence of the key `key` in `stream`.
fn keyed(stream: &str, key: &DesignOccurrenceKey, sources: &Sources<'_>) -> Option<OccurrenceId> {
    let id = crate::record_ids::neutral_component_occurrence_id(key);
    let path = cadmpeg_ir::ids::Identity::from(id.clone())
        .key()
        .as_str()
        .to_ascii_lowercase();
    if sources.paths.ambiguous(stream, &[path]) {
        return sources.keyed_in(stream, key);
    }
    Some(sources.paths.resolve_id(stream, &id).unwrap_or(id)).filter(|id| sources.projected(id))
}

/// A path of occurrence keys that a step of a component-mirror item copies:
/// the stream, the record of the item, and the keys.
type MirroredPath = (String, u64, Vec<DesignOccurrenceKey>);

/// The occurrences that the steps of each component-mirror item copy.
fn mirrored_paths(scopes: &[DesignParameterScope]) -> HashSet<MirroredPath> {
    scopes
        .iter()
        .filter_map(|scope| {
            let stored = scope.derived_instance_construction()?;
            let step = stored.component_mirror.as_ref()?;
            Some((
                cadmpeg_f3d_native::ids::native_stream(&scope.id)?.to_owned(),
                stored.reference.target,
                step.seed_path.clone(),
            ))
        })
        .filter(|(_, _, path)| !path.is_empty())
        .collect()
}

/// The occurrence whose mirror image the step `scope` places. A step whose
/// path extends the path of another step of its item copies a component that
/// the mirrored component contains: the copy is no mirror image of its own.
fn mirror_seed(
    scope: &DesignParameterScope,
    stored: &DesignDerivedInstanceConstruction,
    mirrored: &HashSet<MirroredPath>,
    sources: &Sources<'_>,
    losses: &mut Vec<LossNote>,
) -> Option<OccurrenceId> {
    let step = stored.component_mirror.as_ref()?;
    if stored.places_no_source() {
        return None;
    }
    let stream = cadmpeg_f3d_native::ids::native_stream(&scope.id)?;
    let nested = (1..step.seed_path.len()).any(|count| {
        mirrored.contains(&(
            stream.to_owned(),
            stored.reference.target,
            step.seed_path[..count].to_vec(),
        ))
    });
    if nested {
        return None;
    }
    let seed = step
        .seed_path
        .last()
        .and_then(|seed| keyed(stream, seed, sources));
    if seed.is_none() {
        losses.push(F3dLossCode::FeatureOccurrencePathUnresolved.note(format!(
            "{} is a step of a component mirror whose seed has no unique occurrence path; it is stated as the placement of its copy.",
            scope.id
        )));
    }
    seed
}

fn copied(
    scope: &DesignParameterScope,
    operation: &DesignCopyPasteComponentOperation,
    sources: &Sources<'_>,
    losses: &mut Vec<LossNote>,
) -> Option<DesignPlacedOccurrences> {
    let stream = cadmpeg_f3d_native::ids::native_stream(&scope.id)
        .unwrap_or(cadmpeg_f3d_native::ids::DEFAULT_STREAM);
    let occurrence = sources.keyed_in(stream, &operation.copied_occurrence_guid);
    if occurrence.is_none() {
        losses.push(
            F3dLossCode::FeatureOccurrencePathUnresolved
                .note("a component feature has no unique expanded occurrence path"),
        );
    }
    occurrence.map(DesignPlacedOccurrences::joined)
}

fn pasted(
    scope: &DesignParameterScope,
    sources: &Sources<'_>,
    losses: &mut Vec<LossNote>,
) -> Option<DesignPlacedOccurrences> {
    let intent = scope.occurrence_transfer_intent.as_ref()?;
    let stream = cadmpeg_f3d_native::ids::native_stream(&scope.id)?;
    let record = intent.occurrence_record_index?;
    let mut carriers = sources.carriers.iter().filter(|carrier| {
        cadmpeg_f3d_native::ids::native_stream(&carrier.id) == Some(stream)
            && carrier.record_index == record
    });
    let local = carriers.next();
    if carriers.next().is_some() {
        return None;
    }
    let local = local
        .filter(|carrier| {
            intent
                .component_record_index
                .is_none_or(|component| component == carrier.component_record_index)
        })
        .map(|carrier| {
            let stored = carrier.pose().rows();
            (carrier.id.as_str(), stored)
        });
    let external = sources
        .references
        .iter()
        .filter(|reference| {
            reference.placement_source.as_ref().is_some_and(|source| {
                source.stream == stream && source.carrier_record_index == u64::from(record)
            })
        })
        .map(|reference| (reference.id.as_str(), pose_rows(reference.transform)));
    let mut joined = local
        .into_iter()
        .chain(external)
        .filter_map(|(native, stored)| Some((sources.placed_by(native)?, stored)));
    let (Some((occurrence, stored)), None) = (joined.next(), joined.next()) else {
        return None;
    };
    let reason = match intent.target_transform {
        None => Some("which does not read"),
        Some(target) => (!placements_agree(target.rows(), stored))
            .then_some("which is not the placement that its occurrence stores"),
    };
    if let Some(reason) = reason {
        let feature = crate::record_ids::neutral_feature_id(scope);
        losses.push(
            F3dLossCode::FeatureDesignOperandOmitted
                .note(format!(
                    "feature {feature}: the design operation does not state {PASTED_PLACEMENT}, {reason}."
                ))
                .with_entity(feature.as_str())
                .with_fields([PASTED_PLACEMENT]),
        );
    }
    Some(DesignPlacedOccurrences::joined(occurrence.id.clone()))
}

fn repeated(
    scope: &DesignParameterScope,
    run: &DesignComponentPatternRun,
    sources: &Sources<'_>,
) -> Option<DesignPlacedOccurrences> {
    let stream = cadmpeg_f3d_native::ids::native_stream(&scope.id)
        .unwrap_or(cadmpeg_f3d_native::ids::DEFAULT_STREAM);
    let joined = |key: &DesignOccurrenceKey| {
        sources
            .keyed_in(stream, key)
            .filter(|id| sources.projected(id))
    };
    let mut placed = DesignPlacedOccurrences::default();
    placed
        .occurrences
        .extend(run.seeds.iter().map(joined).collect::<Option<Vec<_>>>()?);
    let copies = || run.instances.iter().flat_map(|instance| &instance.copies);
    match copies()
        .map(|copy| joined(&copy.occurrence_guid))
        .collect::<Option<Vec<_>>>()
    {
        Some(occurrences) => placed.occurrences.extend(occurrences),
        None => placed
            .unjoined
            .extend(copies().map(|copy| u64::from(copy.step_record_index))),
    }
    placed
        .unjoined
        .extend(run.unlisted_steps.iter().map(|step| u64::from(*step)));
    Some(placed)
}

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
    let stream = cadmpeg_f3d_native::ids::native_stream(&scope.id)
        .unwrap_or(cadmpeg_f3d_native::ids::DEFAULT_STREAM);
    let occurrences = std::iter::once(seed)
        .chain(generated)
        .map(|instance| {
            sources
                .keyed_in(stream, &instance.occurrence_guid)
                .filter(|id| sources.projected(id))
        })
        .collect::<Option<_>>()?;
    Some(DesignPlacedOccurrences {
        occurrences,
        ..DesignPlacedOccurrences::default()
    })
}

#[cfg(test)]
pub(crate) mod tests;
