// SPDX-License-Identifier: Apache-2.0
//! SLDPRT Parasolid B-rep streams.
//!
//! [`xt_host`] decodes one site's partition, deltas, or plain streams through
//! the shared XT driver and binds the `SolidWorks` attribute facts.
//! [`site`] holds the decoded site and its site qualification. [`patch`]
//! writes value changes into retained streams in place.

mod approximation;
pub(crate) mod attrib;
pub(crate) mod entity;
mod identity;
pub(crate) mod patch;
pub(crate) mod xt_host;
mod xt_loss;

pub(crate) mod feature_source;
pub(crate) mod site;

/// The native persistent identity shared by B-rep face attributes and display
/// tessellation references.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct PersistentFaceIdentity {
    /// Native history-feature object identifier.
    pub(crate) feature_source_id: feature_source::FeatureSourceId,
    /// Face identity local to the producing feature.
    pub(crate) local_id: u32,
    /// Optional signed path fields stored as their native u32 bit patterns.
    pub(crate) trailing_fields: Vec<u32>,
}
