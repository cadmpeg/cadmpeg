// SPDX-License-Identifier: Apache-2.0
//! The result bodies that a feature record names.

use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ids::FeatureId;

use crate::record_identity::RecordIdentity;

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FeatureResult {
    pub(crate) output_of: FeatureId,
    pub(crate) bodies: Vec<NonBlankString>,
    pub(crate) edges: Vec<NonBlankString>,
    pub(crate) native_ref: String,
}

impl FeatureResult {
    pub(crate) fn new(
        source: &RecordIdentity,
        bodies: Vec<NonBlankString>,
        native_ref: String,
    ) -> Result<Option<Self>, CodecError> {
        let distinct = bodies
            .iter()
            .collect::<std::collections::HashSet<_>>()
            .len();
        if bodies.is_empty() || distinct != bodies.len() {
            return Ok(None);
        }
        Ok(Some(Self {
            output_of: crate::record_identity::history_feature_id(source)?,
            bodies,
            edges: Vec::new(),
            native_ref,
        }))
    }
}
