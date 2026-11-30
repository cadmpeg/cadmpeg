// SPDX-License-Identifier: Apache-2.0
//! The result bodies that a feature record names.

use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::features::FeatureId;
use cadmpeg_ir::ids::IdentityKey;

use crate::record_identity::RecordIdentity;

/// The surface-body wrappers that the result slot of one feature names.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FeatureResult {
    /// The key of the feature record.
    pub(crate) key: IdentityKey,
    /// The feature whose result it is.
    pub(crate) output_of: FeatureId,
    /// Wrapper record ids, distinct and in slot order.
    pub(crate) bodies: Vec<NonBlankString>,
    /// The edges of the result that later features name.
    pub(crate) edges: Vec<NonBlankString>,
    /// The record that holds the wrappers.
    pub(crate) native_ref: String,
}

impl FeatureResult {
    /// The result of the feature record `source`, held by the record
    /// `native_ref`. `None` when it names no wrapper or names one twice.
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
            key: source.key()?,
            output_of: super::history_feature_id(source)?,
            bodies,
            edges: Vec::new(),
            native_ref,
        }))
    }
}
