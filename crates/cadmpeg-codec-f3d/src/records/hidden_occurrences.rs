// SPDX-License-Identifier: Apache-2.0
//! Hidden-occurrence native record definitions.

/// Type GUID of the hidden-occurrence record.
pub(crate) const HIDDEN_OCCURRENCE_TYPE_GUID: &str = "2BB3BB69-B0FD-4D56-B4CD-DEBD30847BE3";

/// One hidden-occurrence record resolved against the occurrence carriers of
/// its stream.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignHiddenOccurrence {
    pub(crate) id: String,
    /// Native scope of the Design `BulkStream` that holds the record.
    pub(crate) stream: String,
    /// Record index of the hidden-occurrence record.
    pub(crate) record_index: u32,
    /// Record index of the hidden occurrence carrier.
    pub(crate) target: u32,
    /// Record indexes of the carriers that the path names before the target,
    /// in record order without repeats.
    pub(crate) ancestors: Vec<u32>,
    /// What the record hides.
    pub(crate) part: HiddenPart,
}

/// What a hidden-occurrence record hides.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) enum HiddenPart {
    /// The target occurrence.
    Target,
    /// The occurrence of this placement record of the design that the
    /// target, an external occurrence, places; the target stays displayed.
    Contained(u64),
    /// An occurrence in a design that the target's design places in turn;
    /// the target stays displayed.
    Nested,
}
