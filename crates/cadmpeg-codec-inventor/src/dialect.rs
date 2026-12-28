// SPDX-License-Identifier: Apache-2.0
//! Inventor dialect identity: which registry row a document is, and how it was
//! admitted.
//!
//! The `*LossCode` template: the enum is internal, registry-generated
//! [`DialectId`] constants are the boundary, [`DialectRecovery::classify`] is
//! the one construction path, and the vocabulary is closed.
//!
//! # Declarations select identity; framing selects admission
//!
//! The `RSeDb` schema and `RSe` Meta Stream marker and version select the row.
//! Framing does not participate in identity. Admission separately requires
//! every declared stream to frame under the selected grammars. A stream that
//! declares schema 31 and metadata version 8 therefore keeps
//! `inventor:cfb3-rse31-meta8` when its body is malformed, with
//! [`Admission::Unverified`](cadmpeg_core::dialect::Admission::Unverified).
//! [`dialect_loss`] returns `None` exactly when admission is
//! [`Admission::Admitted`](cadmpeg_core::dialect::Admission::Admitted).
//!
//! # The row absorbs what the codec does not gate
//!
//! Neither gate refuses. A schema other than 31 leaves the `RSeDb` stream and
//! the segment registry unavailable, and a Meta Stream other than version 8
//! leaves that segment's metadata unread; decode continues in both cases and
//! degrades. That is
//! [`Admission::Unverified`](cadmpeg_core::dialect::Admission::Unverified)
//! exactly, and `using` names `inventor:cfb3-rse31-meta8` because the schema-31
//! registry grammar and the version-8 metadata grammar are the only ones this
//! codec implements — they are the strategy it applied, in the parts it could
//! apply.
//!
//! The pinned id says `cfb3`, and the codec never tests the CFB major version:
//! the shared compound parser accepts major 3 and major 4, and neither row
//! carries a `cfb_major_version` discriminant. A CFB v4 Inventor document
//! therefore classifies as `inventor:cfb3-rse31-meta8` when its `RSe`
//! declarations are the verified ones. Ids are pinned forever, so the name
//! stays and the fact is written down here and in the registry rather than
//! silently corrected. The observed major version is reported under
//! [`DialectMatch::declared`], which is where a declaration the codec does not
//! branch on belongs.
//!
//! # Absence of a declaration is not verification
//!
//! A document with no `RSeDb` stream declares no schema, and a document with no
//! readable Meta Stream declaration declares no metadata version. Neither
//! satisfies a discriminant of `inventor:cfb3-rse31-meta8`, so both land on the
//! totality row.
//!
//! # The declaration decides the label, never whether the grammar is applied
//!
//! `database::parse_database`, `database::parse_registry`,
//! `database::parse_revisions`, and `rse::parse_meta_stream` apply the schema-31
//! and version-8 grammars to every stream, with the band rules of schemas 26
//! and 30 and metadata version 5 where the stream declares them. A stream those
//! grammars cannot frame degrades to `DatabaseState::Unframed` /
//! `DatabaseState::Unreadable`, `ParsedState::Unavailable`, or
//! `SegmentMetaState::Malformed` with its own issue record, which is a
//! structural outcome. So the loss message here states a grammar that was
//! actually applied, and a foreign declaration that parses is still unverified:
//! [`SegmentMetaState::declaration`] reports what the stream said, not what the
//! parse used.
//!
//! [`SegmentMetaState::declaration`]: crate::rse::SegmentMetaState::declaration

use std::collections::BTreeMap;

use cadmpeg_core::dialect::DialectLayers;
use cadmpeg_core::dialect::{DialectId, DialectMatch, Grammar};
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;

use crate::container::{format_class_id, InventorContainer};
use crate::database::RseSchema;
use crate::kernel::ActiveCarrierState;
use crate::loss::InventorLossCode;
use crate::rse::{DatabaseDescriptor, DatabaseState, DocumentKind, MetaStreamDeclaration};
use cadmpeg_asm::dialect::KernelHeaderRef;

#[path = "dialect/registry_ids.rs"]
pub(crate) mod registry_ids;
use self::registry_ids::{INVENTOR_CFB3_RSE31_META8, INVENTOR_IDW, INVENTOR_IPN, INVENTOR_UNKNOWN};

/// Key of the CFB major version in [`DialectMatch::declared`].
///
/// Evidence the codec reports and never branches on: the shared compound
/// parser admits major 3 and major 4 alike.
const DECLARED_CFB_MAJOR_VERSION: &str = "cfb_major_version";
const DECLARED_DOCUMENT_KIND: &str = "document_kind";
const DECLARED_ROOT_CLSID: &str = "root_clsid";
const DECLARED_RSE_DB_SCHEMA: &str = "rse_db_schema";
const DECLARED_META_STREAM_MARKER: &str = "meta_stream_marker";
const DECLARED_META_STREAM_VERSION: &str = "meta_stream_version";

fn join(values: impl IntoIterator<Item = String>) -> String {
    values.into_iter().collect::<Vec<_>>().join(",")
}

/// One row of `crates/cadmpeg-registry/docs/dialects.toml` under the `inventor` namespace.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum InventorDialect {
    /// `RSeDb` schema 31 and `RSe` Meta Stream version 8, both declared.
    Cfb3Rse31Meta8,
    /// Autodesk Inventor Drawing (`.idw`).
    Idw,
    /// Autodesk Inventor Presentation (`.ipn`).
    Ipn,
    Unknown,
}

impl InventorDialect {
    #[cfg(test)]
    const ALL: [Self; 4] = [Self::Cfb3Rse31Meta8, Self::Idw, Self::Ipn, Self::Unknown];

    const fn id(self) -> DialectId {
        match self {
            Self::Cfb3Rse31Meta8 => INVENTOR_CFB3_RSE31_META8,
            Self::Idw => INVENTOR_IDW,
            Self::Ipn => INVENTOR_IPN,
            Self::Unknown => INVENTOR_UNKNOWN,
        }
    }
}

pub(crate) struct DialectRecovery {
    cfb_major_version: u16,
    document_kind: DocumentKind,
    root_clsid: Option<String>,
    schemas: Vec<RseSchema>,
    unframed_schemas: Vec<RseSchema>,
    meta_streams: Vec<MetaStreamDeclaration>,
    unframed_meta_streams: Vec<MetaStreamDeclaration>,
}

impl DialectRecovery {
    pub(crate) fn of(container: &InventorContainer<'_>) -> Self {
        let document_kind = container.document_kind();
        let root_clsid = format_class_id(container.snapshot.root_class());
        let mut schemas = Vec::new();
        for descriptor in &container.rse.databases {
            if let Some(schema) = DatabaseDescriptor::declared_schema(descriptor) {
                schemas.push(schema);
            }
        }
        schemas.sort_unstable_by_key(|left| left.value());
        schemas.dedup();
        let mut unframed_schemas = Vec::new();
        for descriptor in &container.rse.databases {
            if let DatabaseState::Unframed { schema, .. } = &descriptor.state {
                unframed_schemas.push(*schema);
            }
        }
        unframed_schemas.sort_unstable_by_key(|left| left.value());
        unframed_schemas.dedup();
        let mut meta_streams = Vec::new();
        for segment in &container.rse.segments {
            if let Some(declaration) = segment.meta.declaration() {
                meta_streams.push(declaration);
            }
        }
        meta_streams.sort_by(Ord::cmp);
        meta_streams.dedup();
        let mut unframed_meta_streams = Vec::new();
        for segment in &container.rse.segments {
            if let crate::rse::SegmentMetaState::Malformed {
                declared: Some(declared),
                ..
            } = &segment.meta
            {
                unframed_meta_streams.push(declared.clone());
            }
        }
        unframed_meta_streams.sort_by(Ord::cmp);
        unframed_meta_streams.dedup();
        Self {
            cfb_major_version: container.snapshot.major_version(),
            document_kind,
            root_clsid,
            schemas,
            unframed_schemas,
            meta_streams,
            unframed_meta_streams,
        }
    }

    pub(crate) fn classify(&self) -> DialectMatch {
        let schemas_ok = self
            .schemas
            .iter()
            .all(|schema| *schema == RseSchema::SCHEMA_31);
        let meta_ok = self
            .meta_streams
            .iter()
            .all(MetaStreamDeclaration::is_verified);
        let framing_verified =
            self.unframed_schemas.is_empty() && self.unframed_meta_streams.is_empty();
        let companion_dialect = match self.document_kind {
            DocumentKind::Drawing => Some(InventorDialect::Idw),
            DocumentKind::Presentation => Some(InventorDialect::Ipn),
            _ => None,
        };
        let (dialect, admitted) = if let Some(companion) = companion_dialect {
            (companion, schemas_ok && meta_ok && framing_verified)
        } else {
            let identity_verified =
                !self.schemas.is_empty() && schemas_ok && !self.meta_streams.is_empty() && meta_ok;
            let dialect = if identity_verified {
                InventorDialect::Cfb3Rse31Meta8
            } else {
                InventorDialect::Unknown
            };
            (dialect, identity_verified && framing_verified)
        };
        let mut declared = BTreeMap::new();
        declared.insert(
            cadmpeg_core::nonblank_const!(DECLARED_CFB_MAJOR_VERSION),
            self.cfb_major_version.to_string(),
        );
        if companion_dialect.is_some() {
            declared.insert(
                cadmpeg_core::nonblank_const!(DECLARED_DOCUMENT_KIND),
                self.document_kind.label().to_owned(),
            );
            if let Some(clsid) = &self.root_clsid {
                declared.insert(
                    cadmpeg_core::nonblank_const!(DECLARED_ROOT_CLSID),
                    clsid.clone(),
                );
            }
        }
        if !self.schemas.is_empty() {
            declared.insert(
                cadmpeg_core::nonblank_const!(DECLARED_RSE_DB_SCHEMA),
                join(
                    self.schemas
                        .iter()
                        .map(|schema| format!("{}", schema.value())),
                ),
            );
        }
        if !self.meta_streams.is_empty() {
            declared.insert(
                cadmpeg_core::nonblank_const!(DECLARED_META_STREAM_MARKER),
                join(
                    self.meta_streams
                        .iter()
                        .map(|declared| declared.marker.clone()),
                ),
            );
            declared.insert(
                cadmpeg_core::nonblank_const!(DECLARED_META_STREAM_VERSION),
                join(
                    self.meta_streams
                        .iter()
                        .map(|declared| declared.version.to_string()),
                ),
            );
        }
        if admitted {
            DialectMatch::admitted(dialect.id())
        } else {
            DialectMatch::unverified(
                dialect.id(),
                Grammar::of(&InventorDialect::Cfb3Rse31Meta8.id()),
            )
        }
        .with_declared(declared)
    }

    fn unverified_loss(&self) -> LossNote {
        let is_companion = matches!(
            self.document_kind,
            DocumentKind::Drawing | DocumentKind::Presentation
        );
        let mut reasons = Vec::new();
        if !self.unframed_schemas.is_empty() {
            let schemas = join(
                self.unframed_schemas
                    .iter()
                    .map(|schema| format!("{}", schema.value())),
            );
            reasons.push(format!("RSe database schema {schemas} is declared but its body does not frame under the schema-31 grammar"));
        }
        if self.schemas.is_empty() {
            if !is_companion {
                reasons.push("no RSe database stream declares a schema".to_owned());
            }
        } else if self
            .schemas
            .iter()
            .any(|schema| *schema != RseSchema::SCHEMA_31)
        {
            let foreign = join(
                self.schemas
                    .iter()
                    .filter(|schema| **schema != RseSchema::SCHEMA_31)
                    .map(|schema| format!("{}", schema.value())),
            );
            reasons.push(format!("RSe database schema {foreign} is declared"));
        }
        if !self.unframed_meta_streams.is_empty() {
            let markers = join(
                self.unframed_meta_streams
                    .iter()
                    .map(|declared| format!("{:?}", declared.marker)),
            );
            let versions = join(
                self.unframed_meta_streams
                    .iter()
                    .map(|declared| format!("{}", declared.version)),
            );
            reasons.push(format!("RSe segment metadata marker {markers} version {versions} is declared but its body does not frame under the version-8 grammar"));
        }
        if self.meta_streams.is_empty() {
            if !is_companion {
                reasons.push(
                    "no RSe segment metadata stream declares a marker and version".to_owned(),
                );
            }
        } else if self
            .meta_streams
            .iter()
            .any(|declared| !declared.is_verified())
        {
            let markers = join(
                self.meta_streams
                    .iter()
                    .filter(|declared| !declared.is_verified())
                    .map(|declared| format!("{:?}", declared.marker)),
            );
            let versions = join(
                self.meta_streams
                    .iter()
                    .filter(|declared| !declared.is_verified())
                    .map(|declared| format!("{}", declared.version)),
            );
            reasons.push(format!(
                "RSe segment metadata marker {markers} version {versions} is declared"
            ));
        }
        let joined_reasons = reasons.join("; ");
        InventorLossCode::SourceDialectUnverified.note(format!(
            "{}; this decode applied the only Inventor grammars this codec implements — RSe \
             database schema {} and RSe segment metadata marker {:?} version {} — to those \
             streams, and what they did not frame is reported as an unavailable stream with its \
             own issue record",
            joined_reasons,
            RseSchema::SCHEMA_31.value(),
            MetaStreamDeclaration::VERIFIED_MARKER,
            MetaStreamDeclaration::VERIFIED_VERSION
        ))
    }
}

pub(crate) struct ClassifiedDialects {
    pub(crate) layers: DialectLayers,
    pub(crate) losses: Vec<LossNote>,
}

pub(crate) fn classify_container(
    container: &InventorContainer<'_>,
) -> Result<ClassifiedDialects, CodecError> {
    let recovery = DialectRecovery::of(container);
    let matched = recovery.classify();
    let layers = layers(&matched, &container.rse.active_carrier)?;
    let mut losses = Vec::new();
    losses.extend(dialect_loss(&matched, &recovery));
    if let Some(kernel) = layers
        .iter()
        .find(|matched| matched.format() == cadmpeg_asm::dialect::registry_ids::FORMAT)
    {
        losses.extend(kernel_dialect_loss(kernel));
    }
    Ok(ClassifiedDialects { layers, losses })
}

pub(crate) fn dialect_loss(matched: &DialectMatch, recovery: &DialectRecovery) -> Option<LossNote> {
    if matches!(
        matched.admission(),
        cadmpeg_core::dialect::Admission::Admitted
    ) {
        None
    } else {
        Some(recovery.unverified_loss())
    }
}

fn kernel_layer_for_state(state: &ActiveCarrierState<'_>) -> Option<DialectMatch> {
    match state {
        ActiveCarrierState::Selected(carrier) => Some(cadmpeg_asm::dialect::classify(
            match carrier.header.as_ref() {
                Ok(header) => KernelHeaderRef::Binary(header),
                Err(_) => KernelHeaderRef::Unknown,
            },
        )),
        ActiveCarrierState::NotApplicable
        | ActiveCarrierState::Unavailable(_)
        | ActiveCarrierState::Unreadable { .. } => None,
    }
}

pub(crate) fn layers(
    primary: &DialectMatch,
    carrier: &ActiveCarrierState<'_>,
) -> Result<DialectLayers, CodecError> {
    let mut layers = DialectLayers::of(primary.clone());
    if let Some(kernel) = kernel_layer_for_state(carrier) {
        layers.insert(kernel)?;
    }
    Ok(layers)
}

pub(crate) fn kernel_dialect_loss(matched: &DialectMatch) -> Option<LossNote> {
    if matched.format() != cadmpeg_asm::dialect::registry_ids::FORMAT {
        return None;
    }
    if matches!(
        matched.admission(),
        cadmpeg_core::dialect::Admission::Refused
    ) {
        return Some(InventorLossCode::KernelCarrierUnparseable.note(
            "the selected kernel carrier did not expose a parseable ACIS or ASM header; its native records remain retained",
        ));
    }
    cadmpeg_asm::dialect::unverified_message("the active kernel carrier", matched)
        .map(|message| InventorLossCode::KernelDialectUnverified.note(message))
}

#[cfg(test)]
mod tests;
