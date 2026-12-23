// SPDX-License-Identifier: Apache-2.0
//! The occurrence states of the rows that are not active (cadir-v11.md
//! §5.11). A row stores suppression cells of features only. The state of an
//! occurrence in a row follows from the states there of the features that
//! place it (f3d.md §3.1, "Occurrences of a suppressed item").

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::design::configuration::{FeatureStateOverride, OccurrenceOverride, Overrides};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation, OperationFamily};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::document::Design;
use cadmpeg_ir::ids::OccurrenceId;
use cadmpeg_ir::products::Occurrence;
use cadmpeg_ir::report::loss::LossNote;

use crate::loss::F3dLossCode;

/// The features that place one occurrence, with its base state.
struct Placement<'a> {
    suppressed: bool,
    /// Whether it is assumed that the suppression of one of the features
    /// takes the occurrence out of the product.
    assumed: bool,
    /// Each feature with its base suppression.
    by: Vec<(&'a FeatureId, bool)>,
}

impl Placement<'_> {
    fn state(&self, features: &BTreeMap<FeatureId, FeatureStateOverride>) -> bool {
        self.by.iter().all(|(feature, base)| {
            features
                .get(*feature)
                .and_then(|state| state.suppressed)
                .unwrap_or(*base)
        })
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
            .map(|occurrence| (&occurrence.id, occurrence.suppressed == Some(true)))
            .collect::<BTreeMap<_, _>>();
        let mut placements = BTreeMap::new();
        for feature in features {
            let (placed, assumed) = placed(&feature.definition.operation);
            for id in placed {
                let Some(suppressed) = base.get(id) else {
                    continue;
                };
                let placement = placements.entry(id).or_insert_with(|| Placement {
                    suppressed: *suppressed,
                    assumed: false,
                    by: Vec::new(),
                });
                placement.assumed |= assumed;
                placement.by.push((&feature.id, suppressed_base(feature)));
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

    /// Whether each occurrence state of `overrides` follows from its feature
    /// states.
    pub(super) fn follow(&self, overrides: &Overrides) -> bool {
        if overrides.occurrences.is_empty() {
            return true;
        }
        let states = self.states(&overrides.features);
        overrides
            .occurrences
            .iter()
            .all(|(id, state)| states.get(id) == Some(state))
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

/// The occurrences that `operation` creates, and whether it is assumed that
/// its suppression takes them out of the product. A `CutPaste` moves an
/// occurrence that another feature creates.
fn placed(operation: &FeatureOperation) -> (Vec<&OccurrenceId>, bool) {
    let (occurrences, settings) = match operation {
        FeatureOperation::Place(place) => (vec![&place.occurrence], &place.source_settings),
        FeatureOperation::PlaceSet(set) => (set.occurrences.iter().collect(), &set.source_settings),
        FeatureOperation::ComponentPattern(pattern) => {
            let instances = pattern.instances.iter();
            return (
                instances
                    .flat_map(|instance| &instance.occurrences)
                    .collect(),
                true,
            );
        }
        _ => return (Vec::new(), false),
    };
    match item_kind(settings) {
        Some("CutPaste") => (Vec::new(), false),
        kind => (occurrences, kind == Some("Component Insert")),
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
            "f3d:CopyPaste",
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
/// the features leave open.
pub(in crate::design_v11) fn state(
    design: &mut Design,
    occurrences: &[Occurrence],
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
    let mut assumed = 0_usize;
    let mut unnamed = Vec::new();
    let mut alone = BTreeSet::new();
    for configuration in &mut design.configurations {
        if active.contains(&configuration.id) {
            continue;
        }
        let states = placements.states(&configuration.overrides.features);
        assumed += states
            .keys()
            .filter(|id| placements.0.get(*id).is_some_and(|held| held.assumed))
            .count();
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
            if open(&feature.definition.operation) {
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
        configuration.overrides.occurrences.extend(states);
    }
    let differing = placements
        .0
        .iter()
        .filter(|(_, placement)| !placement.agrees())
        .map(|(id, _)| id.as_str())
        .collect::<Vec<_>>();
    if assumed != 0 {
        losses.push(F3dLossCode::FeatureOccurrenceSuppressionAssumed.note(format!(
            "{assumed} occurrence state(s) of configurations follow the suppression of a Component Insert or rectangular component pattern (open item DR-4567)"
        )));
    }
    for (count, what, named) in [
        (
            differing.len(),
            "occurrence(s) do not take the suppression that the active configuration row gives the features that create them, and no other configuration states their suppression",
            differing.join(" "),
        ),
        (
            unnamed.len(),
            "configuration cell(s) change the suppression of a feature that does not name each occurrence that it creates; an occurrence that is not named keeps its state of the active configuration",
            unnamed.join("; "),
        ),
        (
            alone.len(),
            "suppressed occurrence(s) that no feature names keep that state in each configuration, also where a row computes a feature that the active row suppresses",
            alone.into_iter().collect::<Vec<_>>().join(" "),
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
