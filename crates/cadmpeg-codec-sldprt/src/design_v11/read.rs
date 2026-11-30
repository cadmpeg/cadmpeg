// SPDX-License-Identifier: Apache-2.0
//! The records the design is stated from.

pub(super) mod objects;
pub(super) mod selections;

use cadmpeg_core::CodecError;
use cadmpeg_ir::design::feature::Feature;

use crate::records::{self, FeatureHistory, FeatureInputLane, HistoryFeatures};
use crate::resolved_features::datums::Datums;

use self::objects::Objects;
use self::selections::Hops;

/// The history and the `ResolvedFeatures` lanes of a part, and what is read
/// from them.
pub(super) struct Read<'a> {
    pub(super) histories: &'a [FeatureHistory],
    pub(super) lanes: &'a [FeatureInputLane],
    pub(super) datums: &'a Datums,
    /// The datums of each configuration that is not active, read from its own
    /// lane.
    pub(super) configured: Vec<&'a Datums>,
    hops: Hops,
    pub(super) objects: Objects,
    /// The document's angular tolerance.
    pub(super) angular: f64,
    records: HistoryFeatures<'a>,
}

impl<'a> Read<'a> {
    pub(super) fn new(
        histories: &'a [FeatureHistory],
        lanes: &'a [FeatureInputLane],
        datums: &'a Datums,
        configured: Vec<&'a Datums>,
        hops: Hops,
        angular: f64,
        form_padding: Option<usize>,
    ) -> Result<Self, CodecError> {
        Ok(Self {
            histories,
            lanes,
            datums,
            configured,
            hops,
            objects: Objects::read(histories, lanes, form_padding)?,
            angular,
            records: HistoryFeatures::new(histories),
        })
    }

    /// The history record of `feature`.
    pub(super) fn record(&self, feature: &Feature) -> Option<&'a records::Feature> {
        self.records.get(feature.native_ref.as_deref()?)
    }

    /// The one history record whose source id is `source`.
    pub(super) fn record_of_source(&self, source: u32) -> Option<&'a records::Feature> {
        let mut found = self
            .histories
            .iter()
            .flat_map(|history| &history.features)
            .filter(|record| record.source_value() == Some(source));
        let record = found.next()?;
        found.next().is_none().then_some(record)
    }
}
