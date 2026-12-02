// SPDX-License-Identifier: Apache-2.0
//! The configurations of a part.

use std::collections::BTreeMap;

use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::SourceMeta;
use cadmpeg_ir::features::selections::DistinctMembers;
use cadmpeg_ir::features::ConfigurationId;
use cadmpeg_ir::ids::BodyId;

use crate::history::project::neutral_configuration_id;
use crate::records::FeatureHistory;

/// A configuration: a history record, or a stored partition that no history
/// record names.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Configuration {
    pub(crate) id: ConfigurationId,
    pub(crate) ordinal: u32,
    pub(crate) active: bool,
    /// The index of its partition.
    pub(crate) source_index: Option<u32>,
    pub(crate) name: Option<String>,
    pub(crate) material: Option<String>,
    pub(crate) properties: BTreeMap<NonBlankString, String>,
    /// The bodies of its partition, where the decode holds it.
    pub(crate) bodies: Option<DistinctMembers<BodyId>>,
    pub(crate) native_ref: Option<String>,
}

impl Configuration {
    /// Its `id` property and its ordinal, which name the slot of its lane.
    pub(crate) fn slot(&self) -> (Option<&str>, u32) {
        (self.properties.get("id").map(String::as_str), self.ordinal)
    }

    /// Whether the file flags it as needing a rebuild.
    pub(crate) fn needs_update(&self, source: Option<&SourceMeta>) -> bool {
        crate::decode::configuration_source_needs_update(source, self.slot(), self.source_index)
    }

    /// Its name and its partition index, which the document's active
    /// configuration selects.
    pub(crate) fn selector(&self) -> (Option<&str>, Option<u32>) {
        (self.name.as_deref(), self.source_index)
    }
}

/// The configurations of `histories`, of which none is active yet.
pub(crate) fn read(histories: &[FeatureHistory]) -> Result<Vec<Configuration>, CodecError> {
    histories
        .iter()
        .flat_map(|history| &history.configurations)
        .map(|record| {
            Ok(Configuration {
                id: neutral_configuration_id(&record.id)?,
                ordinal: record.ordinal,
                active: false,
                source_index: record.partition_index(),
                name: Some(record.name.clone()),
                material: record.material.clone(),
                properties: record.properties.clone(),
                bodies: None,
                native_ref: Some(record.id.clone()),
            })
        })
        .collect()
}

/// The configuration of the history record `record`.
pub(crate) fn of_record<'a>(
    configurations: &'a [Configuration],
    record: &str,
) -> Option<&'a Configuration> {
    configurations
        .iter()
        .find(|configuration| configuration.native_ref.as_deref() == Some(record))
}
