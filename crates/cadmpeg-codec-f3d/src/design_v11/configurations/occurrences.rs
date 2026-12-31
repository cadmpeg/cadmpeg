// SPDX-License-Identifier: Apache-2.0
//! The occurrence states of the rows that are not active (cadir-v11.md
//! §5.11). A row stores suppression cells of features only. The state of an
//! occurrence in a row follows from the states there of the features that
//! place it (f3d.md §3.1, "Occurrences of a suppressed item").

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::design::configuration::{FeatureStateOverride, OccurrenceOverride, Overrides};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation, OperationFamily};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::document::Design;
use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::products::Occurrence;
use cadmpeg_ir::report::loss::LossNote;

use crate::design::components::suppressed::inserts_with_unnamed_occurrences;
use crate::loss::F3dLossCode;
use cadmpeg_f3d_native::records::feature::assembly_features::{
    DesignComponentOccurrence, DesignDerivedInstanceConstruction,
};
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::xref::XrefReference;

/// A feature that places an occurrence.
struct Creator<'a> {
    feature: &'a FeatureId,
    /// Its base suppression.
    suppressed: bool,
    /// Its position in the features of the design.
    position: usize,
    /// It copies an occurrence of the component, so the suppression of an
    /// earlier item can suppress it.
    copies: bool,
}

impl Creator<'_> {
    fn cell(&self, features: &BTreeMap<FeatureId, FeatureStateOverride>) -> Option<bool> {
        features
            .get(self.feature)
            .and_then(|state| state.suppressed)
    }
}

/// The features that place one occurrence, with its base state.
struct Placement<'a> {
    prototype: &'a ProductDefinitionId,
    suppressed: bool,
    /// Whether it is assumed that the suppression of one of the features
    /// takes the occurrence out of the product.
    assumed: bool,
    by: Vec<Creator<'a>>,
}

impl Placement<'_> {
    fn state(&self, features: &BTreeMap<FeatureId, FeatureStateOverride>) -> bool {
        self.by
            .iter()
            .all(|creator| creator.cell(features).unwrap_or(creator.suppressed))
    }

    /// Whether the base state of the occurrence is that of its features.
    fn agrees(&self) -> bool {
        self.state(&BTreeMap::new()) == self.suppressed
    }
}

/// The occurrences that the features of a design place.
pub(super) struct Placements<'a>(BTreeMap<&'a OccurrenceId, Placement<'a>>);

impl<'a> Placements<'a> {
    pub(super) fn new(features: &'a [Feature], occurrences: &'a [Occurrence]) -> Self {
        let base = occurrences
            .iter()
            .map(|occurrence| (&occurrence.id, occurrence))
            .collect::<BTreeMap<_, _>>();
        let mut placements = BTreeMap::new();
        for (position, feature) in features.iter().enumerate() {
            let (placed, assumed, copies) = placed(&feature.definition.operation);
            for id in placed {
                let Some(occurrence) = base.get(id) else {
                    continue;
                };
                let placement = placements.entry(id).or_insert_with(|| Placement {
                    prototype: &occurrence.prototype,
                    suppressed: occurrence.suppressed == Some(true),
                    assumed: false,
                    by: Vec::new(),
                });
                placement.assumed |= assumed;
                placement.by.push(Creator {
                    feature: &feature.id,
                    suppressed: suppressed_base(feature),
                    position,
                    copies,
                });
            }
        }
        Self(placements)
    }

    /// The occurrence states that differ from the base states where the
    /// features take the states `features`. An occurrence whose base state is
    /// not that of its features has none.
    fn states(
        &self,
        features: &BTreeMap<FeatureId, FeatureStateOverride>,
    ) -> BTreeMap<OccurrenceId, OccurrenceOverride> {
        self.0
            .iter()
            .filter(|(_, placement)| placement.agrees())
            .filter_map(|(id, placement)| {
                let suppressed = placement.state(features);
                (suppressed != placement.suppressed).then(|| {
                    (
                        (*id).clone(),
                        OccurrenceOverride {
                            suppressed: Some(suppressed),
                            ..OccurrenceOverride::default()
                        },
                    )
                })
            })
            .collect()
    }

    /// The occurrences that can change with another occurrence of their
    /// component: a feature of the other one takes in `features` another state
    /// than its base state, which both share, and a feature that copies the
    /// component has no state there. `ordered` asks that the copying feature
    /// is the later one.
    fn dependents(
        &self,
        features: &BTreeMap<FeatureId, FeatureStateOverride>,
        ordered: bool,
    ) -> BTreeSet<&'a OccurrenceId> {
        let mut changed = BTreeMap::<_, Vec<_>>::new();
        for (id, placement) in &self.0 {
            for creator in &placement.by {
                if creator
                    .cell(features)
                    .is_some_and(|cell| cell != creator.suppressed)
                {
                    changed
                        .entry((placement.prototype, creator.suppressed))
                        .or_default()
                        .push((*id, creator.position));
                }
            }
        }
        self.0
            .iter()
            .filter(|(_, placement)| {
                placement.agrees() && placement.state(features) == placement.suppressed
            })
            .filter(|(id, placement)| {
                changed
                    .get(&(placement.prototype, placement.suppressed))
                    .is_some_and(|sources| {
                        placement.by.iter().any(|creator| {
                            creator.copies
                                && creator.cell(features).is_none()
                                && sources.iter().any(|(source, position)| {
                                    source != *id && (!ordered || *position < creator.position)
                                })
                        })
                    })
            })
            .map(|(id, _)| *id)
            .collect()
    }

    /// Whether each occurrence state of `overrides` follows from its feature
    /// states, or states as present an occurrence that can change with them.
    pub(super) fn follow(&self, overrides: &Overrides) -> bool {
        if overrides.occurrences.is_empty() {
            return true;
        }
        let mut states = self.states(&overrides.features);
        for id in self.dependents(&overrides.features, false) {
            if self.0.get(id).is_some_and(|placement| placement.suppressed) {
                states.insert(id.clone(), present());
            }
        }
        overrides
            .occurrences
            .iter()
            .all(|(id, state)| states.get(id) == Some(state))
    }
}

fn present() -> OccurrenceOverride {
    OccurrenceOverride {
        suppressed: Some(false),
        ..OccurrenceOverride::default()
    }
}

fn suppressed_base(feature: &Feature) -> bool {
    matches!(feature.suppressed, Some(Dimension::Literal(true)))
}

fn item_kind(settings: &NativeOptions) -> Option<&str> {
    match settings.get("f3d:item_kind")? {
        NativeOption::Text(Dimension::Literal(kind)) => Some(kind.as_str()),
        _ => None,
    }
}

/// The occurrences that `operation` creates, whether it is assumed that its
/// suppression takes them out of the product, and whether it copies an
/// occurrence. A `CutPaste` moves an
/// occurrence that another feature creates.
fn placed(operation: &FeatureOperation) -> (Vec<&OccurrenceId>, bool, bool) {
    let (occurrences, settings) = match operation {
        FeatureOperation::Place(place) => (vec![&place.occurrence], &place.source_settings),
        FeatureOperation::PlaceSet(set) => (set.occurrences.iter().collect(), &set.source_settings),
        FeatureOperation::MirrorComponents(mirror) => {
            let results = mirror.results.iter();
            (
                results.map(|result| &result.occurrence).collect(),
                &mirror.source_settings,
            )
        }
        FeatureOperation::ComponentPattern(pattern) => {
            let instances = pattern.instances.iter();
            return (
                instances
                    .flat_map(|instance| &instance.occurrences)
                    .collect(),
                true,
                true,
            );
        }
        _ => return (Vec::new(), false, false),
    };
    match item_kind(settings) {
        Some("CutPaste") => (Vec::new(), false, false),
        kind => (
            occurrences,
            kind == Some("Component Insert"),
            matches!(kind, Some("CopyPaste" | "DerivedInstance")),
        ),
    }
}

/// Whether `operation` creates occurrences that it does not name.
fn open(operation: &FeatureOperation) -> bool {
    match operation {
        FeatureOperation::Unresolved { family, .. } => matches!(
            family,
            OperationFamily::Place | OperationFamily::PlaceSet | OperationFamily::ComponentPattern
        ),
        FeatureOperation::Native { kind, .. } => [
            "f3d:NewComponent",
            "f3d:BodyToComponent",
            "f3d:B0EEF272-DF39-419E-905C-38FDB5032817",
        ]
        .iter()
        .any(|open| kind.as_str().eq_ignore_ascii_case(open)),
        FeatureOperation::PlaceSet(set) => set.native_options.contains_key("f3d:insert_members"),
        _ => false,
    }
}

/// State in each configuration that is not active the suppression of the
/// occurrences whose state its features change. A loss names the states that
/// the features leave open. The scopes `scopes` tell the copies that store
/// no placement, whose occurrences are suppressed whatever their feature
/// states. With `carriers` and `references` they tell the inserts that can
/// create another occurrence than the one that their feature names.
pub(in crate::design_v11) fn state(
    design: &mut Design,
    occurrences: &[Occurrence],
    scopes: &[DesignParameterScope],
    carriers: &[DesignComponentOccurrence],
    references: &[XrefReference],
    losses: &mut Vec<LossNote>,
) {
    if design.configurations.is_empty() {
        return;
    }
    let placements = Placements::new(&design.features, occurrences);
    let active = design
        .scopes
        .iter()
        .filter_map(|scope| scope.active_configuration.as_ref())
        .collect::<BTreeSet<_>>();
    let unplaced = scopes
        .iter()
        .filter(|scope| {
            scope
                .derived_instance_construction()
                .is_some_and(DesignDerivedInstanceConstruction::places_no_source)
        })
        .map(crate::record_ids::neutral_feature_id)
        .collect::<BTreeSet<_>>();
    let unnamed_inserts =
        inserts_with_unnamed_occurrences(scopes, carriers, references, occurrences);
    let is_unplaced = |placement: &Placement<'_>| {
        placement
            .by
            .iter()
            .any(|creator| unplaced.contains(creator.feature))
    };
    let mut assumed: Option<usize> = Some(0_usize);
    let mut dependent = Vec::new();
    let mut unnamed = Vec::new();
    let mut alone = BTreeSet::new();
    for configuration in &mut design.configurations {
        if active.contains(&configuration.id) {
            continue;
        }
        let states = placements.states(&configuration.overrides.features);
        let assumed_in_row = states
            .keys()
            .filter(|id| placements.0.get(*id).is_some_and(|held| held.assumed))
            .count();
        assumed = assumed.and_then(|total| total.checked_add(assumed_in_row));
        let mut resumes = false;
        for feature in &design.features {
            let base = suppressed_base(feature);
            let own = configuration
                .overrides
                .features
                .get(&feature.id)
                .and_then(|state| state.suppressed);
            if own.is_none_or(|own| own == base) {
                continue;
            }
            resumes |= base;
            if open(&feature.definition.operation) || unnamed_inserts.contains(&feature.id) {
                unnamed.push(format!("{} in {}", feature.id, configuration.id));
            }
        }
        if resumes {
            alone.extend(
                occurrences
                    .iter()
                    .filter(|occurrence| {
                        occurrence.suppressed == Some(true)
                            && !placements.0.contains_key(&occurrence.id)
                    })
                    .map(|occurrence| occurrence.id.as_str()),
            );
        }
        for id in placements.dependents(&configuration.overrides.features, true) {
            let Some(placement) = placements.0.get(id).filter(|held| !is_unplaced(held)) else {
                continue;
            };
            dependent.push(format!("{id} in {}", configuration.id));
            if placement.suppressed {
                configuration
                    .overrides
                    .occurrences
                    .insert(id.clone(), present());
            }
        }
        configuration.overrides.occurrences.extend(states);
    }
    let differing = placements
        .0
        .iter()
        .filter(|(_, placement)| !placement.agrees() && !is_unplaced(placement))
        .map(|(id, _)| id.as_str())
        .collect::<Vec<_>>();
    match assumed {
        Some(0) => {}
        Some(count) => losses.push(F3dLossCode::FeatureOccurrenceSuppressionAssumed.note(format!(
            "{count} occurrence state(s) of configurations follow the suppression of a Component Insert or rectangular component pattern (open item DR-4567)"
        ))),
        None => losses.push(F3dLossCode::FeatureOccurrenceSuppressionAssumed.note(format!(
            "more than {} occurrence state(s) of configurations follow the suppression of a Component Insert or rectangular component pattern (open item DR-4567)",
            usize::MAX
        ))),
    }
    for (count, what, named) in [
        (
            differing.len(),
            "occurrence(s) do not take the suppression that the active configuration row gives the features that create them, and no other configuration states their suppression",
            differing.iter().collect::<crate::loss::named_records::NamedRecords>(),
        ),
        (
            unnamed.len(),
            "configuration cell(s) change the suppression of a feature that does not name each occurrence that it creates; an occurrence that is not named keeps its state of the active configuration",
            unnamed.iter().collect::<crate::loss::named_records::NamedRecords>(),
        ),
        (
            dependent.len(),
            "occurrence(s) are stated as present in a configuration whose row changes an earlier item of the same component and has no cell for the item that copies it; that item can take the suppression of the earlier one",
            dependent.iter().collect::<crate::loss::named_records::NamedRecords>(),
        ),
        (
            alone.len(),
            "suppressed occurrence(s) that no feature names keep that state in each configuration, also where a row computes a feature that the active row suppresses",
            alone.into_iter().collect::<crate::loss::named_records::NamedRecords>(),
        ),
    ] {
        if count != 0 {
            losses.push(F3dLossCode::FeatureOccurrenceSuppressionAssumed.note(format!(
                "{count} {what} (open item DR-4567): {named}"
            )));
        }
    }
}

#[cfg(test)]
mod tests;
