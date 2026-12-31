// SPDX-License-Identifier: Apache-2.0
//! The records the design is stated from.

pub(super) mod objects;
pub(super) mod selections;

use std::cell::OnceCell;
use std::collections::HashMap;

use cadmpeg_ir::design::feature::Feature;
use cadmpeg_ir::design::options::BooleanOp;
use cadmpeg_ir::units::Tolerances;

use crate::classification::{native_object_class, FeatureClass, NativeClassKind};
use crate::history::classify::joins_by_default;
use crate::records::classify;
use crate::records::{self, FeatureHistory, FeatureInputLane, HistoryFeatures};
use crate::resolved_features::datums::Datums;
use crate::resolved_features::feature_sources::FeatureIndex;
use crate::resolved_features::holes::catalog::HoleData;
use crate::resolved_features::holes::hole_data;
use crate::resolved_features::projections::VariableFilletObjects;
use crate::resolved_features::scalars::{name_values, FeatureObjects, LaneObjects};
use crate::resolved_features::stream_votes::StreamVotes;
use crate::sole::sole;

use self::objects::Objects;
use self::selections::Hops;

/// A parameter object that the input stream of a feature holds under a dimension name.
pub(super) struct NamedScalar<'a> {
    lane: &'a FeatureInputLane,
    object: Option<u32>,
    /// The bits of the value of a length.
    length: Option<u64>,
}

pub(super) struct Read<'a> {
    pub(super) histories: &'a [FeatureHistory],
    pub(super) lanes: &'a [FeatureInputLane],
    pub(super) datums: &'a Datums,
    pub(super) document: &'a Datums,
    hops: Hops,
    /// Settles what the streams of the configurations state differently.
    pub(super) votes: StreamVotes,
    pub(super) objects: Objects<'a>,
    pub(super) tolerances: Tolerances,
    pub(super) features: FeatureIndex<'a>,
    records: HistoryFeatures<'a>,
    fillets: VariableFilletObjects<'a>,
    holes: OnceCell<HashMap<String, HoleData>>,
    objects_by_lane: HashMap<&'a str, FeatureObjects<'a, 'a>>,
    named_scalars: HashMap<(&'a str, &'a str), Vec<NamedScalar<'a>>>,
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
        let objects_by_lane = lanes
            .iter()
            .map(|lane| (lane.id.as_str(), FeatureObjects::new(histories, lane)))
            .collect();
        let mut named_scalars = HashMap::<(&'a str, &'a str), Vec<NamedScalar<'a>>>::new();
        for lane in lanes {
            let names = name_values(lane);
            for scalar in &lane.scalars {
                let (Some(feature), Some(&name)) = (
                    scalar.feature_ref.as_deref(),
                    names.get(scalar.name.as_str()),
                ) else {
                    continue;
                };
                named_scalars
                    .entry((feature, name))
                    .or_default()
                    .push(NamedScalar {
                        lane,
                        object: scalar.object_id,
                        length: scalar
                            .value
                            .filter(|_| {
                                scalar.archive_class == Some(records::ArchiveParameterClass::Length)
                            })
                            .map(|value| value.get().to_bits()),
                    });
            }
        }
        Self {
            histories,
            lanes,
            datums,
            document,
            votes: StreamVotes::new(hops.active_slot()),
            hops,
            objects,
            tolerances,
            features: FeatureIndex::new(histories.iter().flat_map(|history| &history.features)),
            records: HistoryFeatures::new(histories),
            fillets: VariableFilletObjects::new(histories, lanes),
            holes: OnceCell::new(),
            objects_by_lane,
            named_scalars,
        }
    }

    pub(super) fn lane_objects(&self, lane: &FeatureInputLane) -> Option<&FeatureObjects<'a, 'a>> {
        self.objects_by_lane.get(lane.id.as_str())
    }

    pub(super) fn named_scalars(&self) -> &HashMap<(&'a str, &'a str), Vec<NamedScalar<'a>>> {
        &self.named_scalars
    }

    pub(super) fn tag_classes(&self) -> &crate::resolved_features::side_generators::LaneTagClasses {
        self.hops.tag_classes()
    }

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

    pub(super) fn record(&self, feature: &Feature) -> Option<&'a records::Feature> {
        self.records.get(feature.native_ref.as_ref()?.as_str())
    }

    pub(super) fn record_of_id(&self, id: &str) -> Option<&'a records::Feature> {
        self.records.get(id)
    }

    pub(super) fn children(&self, owner: &records::Feature) -> Vec<&'a records::Feature> {
        let children = match owner.dissectable_children() {
            Some(children) => children.filter_map(|source| source.parse().ok()).collect(),
            None => self.walked_children(owner),
        };
        children
            .into_iter()
            .filter_map(|source| self.record_of_source(source))
            .filter(|child| classify(child) == Some(FeatureClass::Sketch))
            .collect()
    }

    /// Whether the dimension `name` of `owner` is that of a sketch that the feature consumes: such a
    /// sketch states the same text under that name.
    pub(super) fn shows_sketch_dimension(&self, owner: &records::Feature, name: &str) -> bool {
        let Some(text) = owner.parameters.get(name) else {
            return false;
        };
        let mut sketches = self.children(owner);
        if sketches.is_empty() {
            sketches.extend(self.profile(owner).and_then(|id| self.record_of_id(id)));
        }
        let mut sketches = sketches.iter();
        sketches.any(|sketch| sketch.parameters.get(name) == Some(text))
    }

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

    pub(super) fn property_record(
        &self,
        owner: &records::Feature,
        property: &str,
    ) -> Option<&'a records::Feature> {
        self.record_beside(owner, owner.properties.get(property)?.trim().parse().ok()?)
    }

    pub(super) fn record_beside(
        &self,
        record: &records::Feature,
        source: u32,
    ) -> Option<&'a records::Feature> {
        self.unique(|other| other.source_value() == Some(source) && other.parent == record.parent)
    }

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

    pub(super) fn before(
        &self,
        hole: &records::Feature,
        profile: &records::Feature,
    ) -> Option<&'a records::Feature> {
        if hole.ordinal.checked_add(1) != Some(profile.ordinal) {
            return None;
        }
        sole(
            self.histories
                .iter()
                .filter(|history| history.id == hole.parent)
                .flat_map(|history| &history.features)
                .filter(|record| record.ordinal.checked_add(1) == Some(hole.ordinal))
                .filter(|record| classify(record) == Some(FeatureClass::Sketch)),
        )
    }

    pub(super) fn record_of_name(&self, name: &str) -> Option<&'a records::Feature> {
        self.unique(|record| record.name == name)
    }

    /// The record with the number `source`. Where an inserted part keeps the numbers of its own
    /// features, a node of the document can share one, and no operand names that node.
    pub(super) fn record_of_source(&self, source: u32) -> Option<&'a records::Feature> {
        record_of_source(self.histories, source)
    }

    fn unique(&self, holds: impl Fn(&records::Feature) -> bool) -> Option<&'a records::Feature> {
        let records = self.histories.iter().flat_map(|history| &history.features);
        crate::sole::sole(records.filter(|record| holds(record)))
    }
}

/// The record with the number `source`. Where an inserted part keeps the numbers of its own
/// features, a node of the document can share one, and no operand names that node.
pub(in crate::design_v11::read) fn record_of_source(
    histories: &[FeatureHistory],
    source: u32,
) -> Option<&records::Feature> {
    let unique = |holds: &dyn Fn(&records::Feature) -> bool| {
        crate::sole::sole(
            histories
                .iter()
                .flat_map(|history| &history.features)
                .filter(|record| holds(record)),
        )
    };
    let numbered = |record: &records::Feature| record.source_value() == Some(source);
    unique(&numbered).or_else(|| unique(&|record| numbered(record) && !is_document_node(record)))
}

/// Whether `record` is a node of the feature tree that is no feature.
fn is_document_node(record: &records::Feature) -> bool {
    let class = record.input_class.as_deref().map(native_object_class);
    matches!(class, Some(NativeClassKind::TreeNode(_)))
}
