// SPDX-License-Identifier: Apache-2.0
//! Stable loss vocabulary charged by the sealed decode wrapper.
//!
//! These codes belong to no codec: the wrapper charges them by comparing the
//! content classes the requested depth names with the classes the document
//! holds, for a class a decoder states the source holds beyond the delivered
//! depth, for a product a decoder skipped because the caller's demand does
//! not read it, for the records its normalizer gave up, for an id a decoder
//! emitted twice with different content, for the vertex tolerances it
//! widened or could not measure, and for what the session's XML parses left
//! unread from a DOCTYPE, so every codec reports them under one namespace.

use cadmpeg_core::decode::{ArenaClass, Product};

use crate::report::{
    loss::{LossKind, LossNamespace, LossNote, LossTaxonomy, NamespacedLossKind},
    Severity,
};

const NAMESPACE: LossNamespace<'static> = crate::loss_namespace!("decode");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DecodeLossCode {
    DepthNotDelivered { class: ArenaClass },
    DemandNotDelivered { product: Product },
    IdRepeated,
    NormalizeIncomplete,
    RecordDroppedWith,
    VertexToleranceWidened,
    VertexToleranceUnmeasured,
    XmlExternalSubsetUnread,
    XmlAttributeDefaultsUnapplied,
    XmlExternalEntityUnexpanded,
}

impl DecodeLossCode {
    const fn code(self) -> &'static str {
        match self {
            Self::DepthNotDelivered { .. } => "depth.not-delivered",
            Self::DemandNotDelivered { .. } => "demand.not-delivered",
            Self::IdRepeated => "id.repeated",
            Self::NormalizeIncomplete => "normalize.incomplete",
            Self::RecordDroppedWith => "record.dropped-with",
            Self::VertexToleranceWidened => "geometry.vertex-tolerance-widened",
            Self::VertexToleranceUnmeasured => "geometry.vertex-tolerance-unmeasured",
            Self::XmlExternalSubsetUnread => "xml.external-subset-unread",
            Self::XmlAttributeDefaultsUnapplied => "xml.attribute-defaults-unapplied",
            Self::XmlExternalEntityUnexpanded => "xml.external-entity-unexpanded",
        }
    }

    const fn severity(self) -> Severity {
        match self {
            Self::DepthNotDelivered { .. } => Severity::Error,
            Self::DemandNotDelivered { .. } => Severity::Info,
            Self::IdRepeated => Severity::Error,
            Self::NormalizeIncomplete => Severity::Warning,
            Self::RecordDroppedWith => Severity::Info,
            Self::VertexToleranceWidened => Severity::Info,
            Self::VertexToleranceUnmeasured => Severity::Warning,
            Self::XmlExternalSubsetUnread => Severity::Info,
            Self::XmlAttributeDefaultsUnapplied | Self::XmlExternalEntityUnexpanded => {
                Severity::Warning
            }
        }
    }

    const fn shared_taxonomy(self) -> LossTaxonomy {
        match self {
            Self::DepthNotDelivered {
                class: ArenaClass::Model,
            } => LossTaxonomy::GeometryNotTransferred,
            Self::DepthNotDelivered {
                class: ArenaClass::Design | ArenaClass::Process,
            }
            | Self::DemandNotDelivered { .. } => LossTaxonomy::ParametricRecordOmitted,
            Self::IdRepeated
            | Self::NormalizeIncomplete
            | Self::RecordDroppedWith
            | Self::VertexToleranceWidened
            | Self::VertexToleranceUnmeasured
            | Self::XmlExternalSubsetUnread
            | Self::XmlAttributeDefaultsUnapplied
            | Self::XmlExternalEntityUnexpanded => LossTaxonomy::DecodeDiagnostic,
        }
    }

    /// The strict floor §3.2 states: a given-up id refuses a pinned decode.
    const fn strict_floor(self) -> Option<Severity> {
        match self {
            Self::IdRepeated => Some(Severity::Error),
            Self::DepthNotDelivered { .. }
            | Self::DemandNotDelivered { .. }
            | Self::NormalizeIncomplete
            | Self::RecordDroppedWith
            | Self::VertexToleranceWidened
            | Self::VertexToleranceUnmeasured
            | Self::XmlExternalSubsetUnread
            | Self::XmlAttributeDefaultsUnapplied
            | Self::XmlExternalEntityUnexpanded => None,
        }
    }

    pub(crate) fn kind(self) -> LossKind {
        NamespacedLossKind::new(NAMESPACE, self.code(), self.shared_taxonomy())
            .with_strict_floor(self.strict_floor())
            .into()
    }

    pub(crate) fn note(self, message: impl Into<String>) -> LossNote {
        LossNote::new(self.kind(), message).with_severity(self.severity())
    }
}
