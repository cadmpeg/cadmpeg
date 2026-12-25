// SPDX-License-Identifier: Apache-2.0
//! The records the design is stated from.

pub(super) mod objects;
pub(super) mod selections;

use std::cell::OnceCell;
use std::collections::HashMap;

use cadmpeg_ir::design::feature::Feature;
use cadmpeg_ir::design::options::BooleanOp;
use cadmpeg_ir::units::Tolerances;

use crate::classification::{classify, FeatureClass};
use crate::history::classify::joins_by_default;
use crate::records::{self, FeatureHistory, FeatureInputLane, HistoryFeatures};
use crate::resolved_features::datums::Datums;
use crate::resolved_features::feature_sources::FeatureIndex;
use crate::resolved_features::holes::catalog::HoleData;
use crate::resolved_features::holes::hole_data;
use crate::resolved_features::projections::VariableFilletObjects;
use crate::resolved_features::scalars::LaneObjects;

use self::objects::Objects;
use self::selections::Hops;

/// The history and the `ResolvedFeatures` lanes of a part, and what is read
/// from them.
pub(super) struct Read<'a> {
    pub(super) histories: &'a [FeatureHistory],
    pub(super) lanes: &'a [FeatureInputLane],
    pub(super) datums: &'a Datums,
    /// The datums that every lane of the document states.
    pub(super) document: &'a Datums,
    hops: Hops,
    pub(super) objects: Objects<'a>,
    pub(super) tolerances: Tolerances,
    /// The history features by the sources that they state.
    pub(super) features: FeatureIndex<'a>,
    records: HistoryFeatures<'a>,
    fillets: VariableFilletObjects<'a>,
    /// What the data records of each hole state, by the id of its record.
    holes: OnceCell<HashMap<String, HoleData>>,
}

impl<'a> Read<'a> {
    pub(super) fn new(
        histories: &'a [FeatureHistory],
        lanes: &'a [FeatureInputLane],
        datums: &'a Datums,
        document: &'a Datums,
        hops: Hops,
        objects: Objects<'a>,
        tolerances: Tolerances,
    ) -> Self {
        Self {
            histories,
            lanes,
            datums,
            document,
            hops,
            objects,
            tolerances,
            features: FeatureIndex::new(histories.iter().flat_map(|history| &history.features)),
            records: HistoryFeatures::new(histories),
            fillets: VariableFilletObjects::new(histories, lanes),
            holes: OnceCell::new(),
        }
    }

    /// The class each identity-hop tag of a lane names, by lane id.
    pub(super) fn tag_classes(&self) -> &crate::resolved_features::side_generators::LaneTagClasses {
        self.hops.tag_classes()
    }

    /// What the data records of the hole `hole` state in the lanes.
    pub(super) fn hole_data(&self, hole: &records::Feature) -> HoleData {
        let holes = self.holes.get_or_init(|| {
            let objects = LaneObjects::new(self.histories, self.lanes);
            self.records
                .iter()
                .filter(|record| classify(record) == Some(FeatureClass::Hole))
                .map(|record| (record.id.clone(), hole_data(&objects, record)))
                .collect()
        });
        holes.get(&hole.id).cloned().unwrap_or(HoleData::UNSTATED)
    }

    /// The history record of `feature`.
    pub(super) fn record(&self, feature: &Feature) -> Option<&'a records::Feature> {
        self.records.get(feature.native_ref.as_ref()?.as_str())
    }

    /// The history record whose id is `id`.
    pub(super) fn record_of_id(&self, id: &str) -> Option<&'a records::Feature> {
        self.records.get(id)
    }

    /// The sketches that the record `owner` lists as its children, in order,
    /// or those that its object names where the record has no list.
    pub(super) fn children(&self, owner: &records::Feature) -> Vec<&'a records::Feature> {
        let children = match owner.properties.get("DissectableChildren") {
            Some(children) => children
                .split(',')
                .filter_map(|source| source.trim().parse().ok())
                .collect(),
            None => self.walked_children(owner),
        };
        children
            .into_iter()
            .filter_map(|source| self.record_of_source(source))
            .filter(|child| classify(child) == Some(FeatureClass::Sketch))
            .collect()
    }

    /// The record of the profile of `owner`, where the history or its lanes
    /// name one unambiguously.
    pub(super) fn profile(&self, owner: &records::Feature) -> Option<&str> {
        if owner.properties.contains_key("Profile") {
            let profile = self.property_record(owner, "Profile")?;
            return (classify(profile) == Some(FeatureClass::Sketch))
                .then_some(profile.id.as_str());
        }
        if let [profile] = self.children(owner)[..] {
            return Some(&profile.id);
        }
        if let Some(profile) = self.objects.profiles.get(owner.id.as_str()) {
            return Some(profile);
        }
        let revolutions = &self.objects.revolutions;
        let source = revolutions.inputs.get(&owner.id)?.profile?;
        let profile = self.unique(|record| {
            let assigned = revolutions.sources.get(record.id.as_str()).copied();
            record.source_value().or(assigned) == Some(source)
        })?;
        Some(&profile.id)
    }

    /// The uniquely named record of an individual source-id property, in
    /// the same history as its owner.
    pub(super) fn property_record(
        &self,
        owner: &records::Feature,
        property: &str,
    ) -> Option<&'a records::Feature> {
        self.record_beside(owner, owner.properties.get(property)?.trim().parse().ok()?)
    }

    /// The one record whose source id is `source` in the history of `record`.
    pub(super) fn record_beside(
        &self,
        record: &records::Feature,
        source: u32,
    ) -> Option<&'a records::Feature> {
        self.unique(|other| other.source_value() == Some(source) && other.parent == record.parent)
    }

    /// The operation of the extrusion `record`: the one that it or its lanes
    /// state, else a join by default.
    pub(super) fn extrusion_operation(&self, record: &records::Feature) -> Option<BooleanOp> {
        self.objects
            .operations
            .get(&record.id)
            .cloned()
            .or_else(|| {
                let mut histories = self.histories.iter();
                let history = histories.find(|history| history.id == record.parent)?;
                joins_by_default(record, &history.features).then_some(BooleanOp::Join)
            })
    }

    /// The other sketch, where the two records after `hole` are `profile` and
    /// one more sketch.
    pub(super) fn beside(
        &self,
        hole: &records::Feature,
        profile: &records::Feature,
    ) -> Option<&'a records::Feature> {
        let mut after = self
            .histories
            .iter()
            .filter(|history| history.id == hole.parent)
            .flat_map(|history| &history.features)
            .filter(|record| {
                record
                    .source_ordinal()
                    .checked_sub(hole.source_ordinal())
                    .is_some_and(|after| (1..=2).contains(&after))
            })
            .filter(|record| classify(record) == Some(FeatureClass::Sketch));
        match (after.next(), after.next(), after.next()) {
            (Some(first), Some(second), None) if first.id == profile.id => Some(second),
            (Some(first), Some(second), None) if second.id == profile.id => Some(first),
            _ => None,
        }
    }

    /// The sketch just before the hole `hole` in its history, where its
    /// generated profile `profile` is the record just after it.
    pub(super) fn before(
        &self,
        hole: &records::Feature,
        profile: &records::Feature,
    ) -> Option<&'a records::Feature> {
        if hole.ordinal.checked_add(1) != Some(profile.ordinal) {
            return None;
        }
        let mut before = self
            .histories
            .iter()
            .filter(|history| history.id == hole.parent)
            .flat_map(|history| &history.features)
            .filter(|record| record.ordinal.checked_add(1) == Some(hole.ordinal))
            .filter(|record| classify(record) == Some(FeatureClass::Sketch));
        let sketch = before.next()?;
        before.next().is_none().then_some(sketch)
    }

    /// The one history record whose name is `name`.
    pub(super) fn record_of_name(&self, name: &str) -> Option<&'a records::Feature> {
        self.unique(|record| record.name == name)
    }

    /// The one history record whose source id is `source`.
    pub(super) fn record_of_source(&self, source: u32) -> Option<&'a records::Feature> {
        self.unique(|record| record.source_value() == Some(source))
    }

    fn unique(&self, holds: impl Fn(&records::Feature) -> bool) -> Option<&'a records::Feature> {
        let records = self.histories.iter().flat_map(|history| &history.features);
        crate::sole::sole(records.filter(|record| holds(record)))
    }
}
