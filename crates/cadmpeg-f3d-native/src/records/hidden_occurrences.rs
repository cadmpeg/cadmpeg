// SPDX-License-Identifier: Apache-2.0
//! Hidden-occurrence native record definitions.

pub const HIDDEN_OCCURRENCE_TYPE_GUID: &str = "2BB3BB69-B0FD-4D56-B4CD-DEBD30847BE3";

/// One hidden-occurrence record resolved against the occurrence carriers of
/// its stream.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesignHiddenOccurrence {
    pub id: String,
    /// Native scope of the Design `BulkStream` that holds the record.
    pub stream: String,
    /// Record index of the hidden-occurrence record.
    pub record_index: u32,
    /// Record index of the last occurrence carrier that the path names, or of
    /// the external occurrence for a part inside its design.
    pub target: u32,
    /// Record indexes of the other carriers of the path.
    pub ancestors: Vec<u32>,
    /// What the record hides.
    pub part: HiddenPart,
}

/// What a hidden-occurrence record hides.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum HiddenPart {
    /// The occurrence of the path that is inside all the others.
    Target,
    /// The occurrence of this placement record of the design that the
    /// target, an external occurrence, places; the target stays displayed.
    Contained(u64),
    /// An occurrence in a design that the target's design places in turn;
    /// the target stays displayed.
    Nested,
}
