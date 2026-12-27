// SPDX-License-Identifier: Apache-2.0
//! The configurations of a part.

use cadmpeg_ir::design::ids::ParameterId;
use std::collections::BTreeMap;
use std::collections::HashMap;
use std::collections::HashSet;

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::ids::ConfigurationId;
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::members::DistinctMembers;
use cadmpeg_ir::provenance::SourceMeta;

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Configuration {
    pub(crate) id: ConfigurationId,
    pub(crate) ordinal: u32,
    pub(crate) active: bool,
    pub(crate) source_index: Option<u32>,
    pub(crate) name: Option<String>,
    pub(crate) material: Option<String>,
    pub(crate) properties: BTreeMap<NonBlankString, String>,
    pub(crate) bodies: Option<DistinctMembers<BodyId>>,
    pub(crate) native_ref: Option<String>,
}

impl Configuration {
    pub(crate) fn slot(&self) -> (Option<&str>, u32) {
        (self.properties.get("id").map(String::as_str), self.ordinal)
    }

    pub(crate) fn needs_update(&self, source: Option<&SourceMeta>) -> bool {
        crate::design_read::configurations::configuration_source_needs_update(
            source,
            self.slot(),
            self.source_index,
        )
    }

    pub(crate) fn selector(&self) -> (Option<&str>, Option<u32>) {
        (self.name.as_deref(), self.source_index)
    }
}

pub(crate) fn of_record<'a>(
    configurations: &'a [Configuration],
    record: &str,
) -> Option<&'a Configuration> {
    configurations
        .iter()
        .find(|configuration| configuration.native_ref.as_deref() == Some(record))
}

pub(crate) fn configuration_source_needs_update(
    source: Option<&cadmpeg_ir::provenance::SourceMeta>,
    (id, ordinal): (Option<&str>, u32),
    source_index: Option<u32>,
) -> bool {
    let slot = id
        .and_then(|value| value.parse::<u32>().ok())
        .or(source_index)
        .unwrap_or(ordinal);
    source
        .and_then(|source| {
            source
                .attributes
                .get(format!("sw_configuration_{slot}_needs_update").as_str())
        })
        .is_some_and(|value| value.eq_ignore_ascii_case("yes"))
}

pub(crate) type ConfigurationSamples = HashMap<ConfigurationId, HashSet<ParameterId>>;
