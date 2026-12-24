// SPDX-License-Identifier: Apache-2.0
//! The suppression of each feature in each configuration (§5.11).
//!
//! The lane of each configuration writes a suppression flag in the
//! feature-object block of each feature (`sldprt.md` §2.3); the archive walk
//! of the lane, or the nesting of its blocks, gives the flag fields of blocks
//! whose inputs are written in place. The base
//! suppression of a feature is the flag of the active configuration's lane,
//! where the feature tree does not state the feature suppressed. Another
//! configuration states its own suppression of a feature where its flag
//! differs from the base. A feature that the feature tree states suppressed
//! keeps that suppression in every configuration, and a loss names each lane
//! that states it built. A loss names each feature whose flag a configuration
//! does not give.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_ir::design::configuration::FeatureStateOverride;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::Feature;
use cadmpeg_ir::design::ids::ConfigurationId;
use cadmpeg_ir::report::loss::LossNote;

use super::Configurations;
use crate::design_read::configurations::Configuration;
use crate::history::configuration::configuration_lane_assignments;
use crate::loss::{NamedCount, SldprtLossCode};
use crate::records::{FeatureHistory, FeatureInputLane, FeatureSource};
use crate::resolved_features::suppression::{flags, Flag, WalkedFields};

/// What the feature tree states of a feature record.
struct Record {
    /// The object identifier of the feature's feature-input objects.
    object: Option<u32>,
    /// Whether the feature tree states the feature suppressed.
    suppressed: bool,
}

/// The suppression flags of each configuration's lane and the features they
/// do not give.
pub(in crate::design_v11) struct Suppression {
    lanes: BTreeMap<ConfigurationId, BTreeMap<u32, Flag>>,
    records: HashMap<String, Record>,
    /// Features in a configuration whose flag is not read.
    unread: NamedCount,
    /// Configurations with no lane read.
    laneless: Vec<ConfigurationId>,
    /// Features in a configuration whose lane states built what the feature
    /// tree states suppressed.
    disagreeing: NamedCount,
}

impl Suppression {
    /// The flags of the lane of each of `configurations`.
    pub(in crate::design_v11) fn read(
        histories: &[FeatureHistory],
        lanes: &[FeatureInputLane],
        configurations: &[Configuration],
        walked: &HashMap<String, WalkedFields>,
    ) -> Self {
        let mut lanes =
            configuration_lane_assignments(configurations.iter().map(Configuration::slot), lanes)
                .into_iter()
                .map(|(configuration, lane)| {
                    (
                        configurations[configuration].id.clone(),
                        flags(&lanes[lane], walked.get(&lanes[lane].id)),
                    )
                })
                .collect::<BTreeMap<_, _>>();
        settle(&mut lanes);
        let records = histories
            .iter()
            .flat_map(|history| &history.features)
            .map(|feature| {
                (
                    feature.id.clone(),
                    Record {
                        object: feature.source_id.and_then(FeatureSource::value),
                        suppressed: feature.suppressed,
                    },
                )
            })
            .collect();
        Self {
            lanes,
            records,
            unread: NamedCount::default(),
            laneless: Vec::new(),
            disagreeing: NamedCount::default(),
        }
    }

    /// States in `features` the base suppression: the flag of the active
    /// configuration of `configurations`, where the feature tree does not
    /// state the feature suppressed.
    pub(in crate::design_v11) fn base(
        &mut self,
        configurations: &Configurations,
        features: &mut [Feature],
    ) {
        let Some(active) = &configurations.active else {
            return;
        };
        for feature in features {
            if feature.suppressed.is_none() {
                continue;
            }
            if self.state(active, feature) == Some(true) {
                feature.suppressed = Some(Dimension::Literal(true));
            }
        }
    }

    /// States in each configuration of `configurations` that is not active
    /// its own suppression of each of `features` where it differs from the
    /// base.
    pub(in crate::design_v11) fn project(
        &mut self,
        configurations: &mut Configurations,
        features: &[Feature],
    ) {
        for record in &mut configurations.records {
            if configurations.active.as_ref() == Some(&record.id) {
                continue;
            }
            for feature in features {
                let Some(Dimension::Literal(base)) = feature.suppressed else {
                    continue;
                };
                let Some(own) = self.state(&record.id, feature) else {
                    continue;
                };
                if own == base {
                    continue;
                }
                record
                    .overrides
                    .features
                    .entry(feature.id.clone())
                    .and_modify(|held| held.suppressed = Some(own))
                    .or_insert(FeatureStateOverride {
                        suppressed: Some(own),
                        definition: None,
                    });
            }
        }
    }

    /// The suppression of `feature` that the lane of `configuration` states,
    /// or `None` where the lane does not give it or the feature tree states
    /// the feature suppressed. Records in the losses each feature whose flag
    /// is not read and each lane that states built a feature the feature tree
    /// states suppressed.
    fn state(&mut self, configuration: &ConfigurationId, feature: &Feature) -> Option<bool> {
        let named = || format!("{} in {}", feature.id.as_str(), configuration.as_str());
        let Some(lane) = self.lanes.get(configuration) else {
            if !self.laneless.contains(configuration) {
                self.laneless.push(configuration.clone());
            }
            return None;
        };
        let record = feature
            .native_ref
            .as_ref()
            .and_then(|record| self.records.get(record.as_str()));
        let flag = record
            .and_then(|record| record.object)
            .and_then(|object| lane.get(&object).copied())
            .unwrap_or(Flag::Unread);
        let tree = record.is_some_and(|record| record.suppressed);
        match (flag, tree) {
            (Flag::Unread | Flag::Unsettled, _) => {
                self.unread.push(&named());
                None
            }
            (Flag::Built, true) => {
                self.disagreeing.push(&named());
                None
            }
            (Flag::Suppressed, true) => None,
            (Flag::Suppressed, false) => Some(true),
            (Flag::Built, false) => Some(false),
        }
    }

    /// The notes of the features whose suppression a lane does not give, and
    /// of the lanes that build a feature the feature tree suppresses.
    pub(in crate::design_v11) fn notes(self) -> Vec<LossNote> {
        let mut laneless = NamedCount::default();
        for configuration in &self.laneless {
            laneless.push(configuration.as_str());
        }
        let unread = SldprtLossCode::DesignConfigurationSuppressionUnread;
        let disagreement = SldprtLossCode::DesignSuppressionLaneDisagreement;
        [
            (
                unread,
                "configurations have no lane whose suppression flags are read; their features \
                 keep the base suppression",
                laneless,
            ),
            (
                unread,
                "pairs of a feature and a configuration whose lane gives no suppression flag \
                 of the feature; the feature keeps the base suppression there",
                self.unread,
            ),
            (
                disagreement,
                "pairs of a feature that the feature tree states suppressed and a \
                 configuration whose lane gives the flag of a built feature; the feature keeps \
                 the feature tree's suppression",
                self.disagreeing,
            ),
        ]
        .into_iter()
        .filter(|(_, _, named)| !named.is_empty())
        .map(|(code, text, named)| code.note(format!("{} {text}: {named}", named.count())))
        .collect()
    }
}

/// States built each feature whose flag place is not settled in a lane of
/// `lanes` where another lane states the feature suppressed: that lane settles
/// the place, and the lane holds `0` there.
fn settle(lanes: &mut BTreeMap<ConfigurationId, BTreeMap<u32, Flag>>) {
    let suppressed = lanes
        .values()
        .flatten()
        .filter(|(_, flag)| **flag == Flag::Suppressed)
        .map(|(&object, _)| object)
        .collect::<BTreeSet<_>>();
    for (object, flag) in lanes.values_mut().flatten() {
        if *flag == Flag::Unsettled && suppressed.contains(object) {
            *flag = Flag::Built;
        }
    }
}
