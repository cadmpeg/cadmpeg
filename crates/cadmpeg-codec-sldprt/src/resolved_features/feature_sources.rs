//! History features by record id and by lane-local object source.

use super::scalars::FeatureObjectNames;
use crate::records::{Feature, FeatureInputLane, FeatureSource, ObjectId};
use std::collections::HashMap;

#[derive(Clone, Copy)]
pub(crate) struct SourcedFeature<'a> {
    pub(crate) feature: &'a Feature,
    source: Option<FeatureSource>,
}

impl<'a> SourcedFeature<'a> {
    /// `feature` with the source it states, or else the one that the lane of
    /// `names` gives its object.
    fn in_lane(feature: &'a Feature, names: &FeatureObjectNames<'_>) -> Self {
        let mut sourced = Self::from(feature);
        if feature.source_id.is_none() && feature.names_object() {
            sourced.source = names
                .of(feature)
                .and_then(|name| name.object_id)
                .and_then(ObjectId::value)
                .and_then(FeatureSource::from_value);
        }
        sourced
    }

    pub(crate) fn source_value(self) -> Option<u32> {
        self.source.and_then(FeatureSource::value)
    }
}

impl<'a> From<&'a Feature> for SourcedFeature<'a> {
    fn from(feature: &'a Feature) -> Self {
        Self {
            feature,
            source: feature.source_id.filter(|_| feature.names_object()),
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum Lookup<'a> {
    Unique(SourcedFeature<'a>),
    /// Several features; holds the first.
    Ambiguous(SourcedFeature<'a>),
}

impl<'a> Lookup<'a> {
    fn first(self) -> SourcedFeature<'a> {
        match self {
            Self::Unique(feature) | Self::Ambiguous(feature) => feature,
        }
    }

    pub(super) fn unique(self) -> Option<SourcedFeature<'a>> {
        match self {
            Self::Unique(feature) => Some(feature),
            Self::Ambiguous(_) => None,
        }
    }
}

/// History features by record id and by object source.
pub(crate) struct FeatureIndex<'a> {
    by_source: HashMap<u32, Lookup<'a>>,
    by_id: HashMap<&'a str, Lookup<'a>>,
}

impl<'a> FeatureIndex<'a> {
    /// `features` by the sources that they state.
    pub(crate) fn new(features: impl IntoIterator<Item = &'a Feature>) -> Self {
        Self::of(features.into_iter().map(SourcedFeature::from))
    }

    /// `features` with the sources that the object names of `lane` add.
    pub(crate) fn for_lane(
        features: impl IntoIterator<Item = &'a Feature>,
        lane: &FeatureInputLane,
    ) -> Self {
        let names = FeatureObjectNames::new(&lane.names);
        Self::of(
            features
                .into_iter()
                .map(|feature| SourcedFeature::in_lane(feature, &names)),
        )
    }

    fn of(features: impl Iterator<Item = SourcedFeature<'a>>) -> Self {
        let mut by_source = HashMap::<u32, Lookup<'a>>::new();
        let mut by_id = HashMap::<&str, Lookup<'a>>::new();
        for feature in features {
            by_id
                .entry(feature.feature.id.as_str())
                .and_modify(|entry| *entry = Lookup::Ambiguous(entry.first()))
                .or_insert(Lookup::Unique(feature));
            if let Some(source) = feature.source_value() {
                by_source
                    .entry(source)
                    .and_modify(|entry| *entry = Lookup::Ambiguous(entry.first()))
                    .or_insert(Lookup::Unique(feature));
            }
        }
        Self { by_source, by_id }
    }

    pub(super) fn by_id(&self, id: &str) -> Option<Lookup<'a>> {
        self.by_id.get(id).copied()
    }

    pub(super) fn by_source(&self, source: u32) -> Option<Lookup<'a>> {
        self.by_source.get(&source).copied()
    }

    /// The first feature with the id `id`.
    pub(crate) fn first_by_id(&self, id: &str) -> Option<SourcedFeature<'a>> {
        self.by_id(id).map(Lookup::first)
    }

    /// The only feature with the object source `source`.
    pub(crate) fn unique_by_source(&self, source: u32) -> Option<SourcedFeature<'a>> {
        self.by_source(source).and_then(Lookup::unique)
    }
}

#[cfg(test)]
mod tests;
