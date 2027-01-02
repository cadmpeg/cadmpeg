// SPDX-License-Identifier: Apache-2.0
//! ISO 23952 QIF XML detection, opening, and container summary.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::collections::BTreeMap;

use cadmpeg_core::container::{
    ContainerEntry, ContainerRole, EntryStorage, VerbatimLabel, VerbatimSize,
};
use cadmpeg_core::decode::{u64_from_index, DecodeContext, View};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::Confidence;
use cadmpeg_ir::{ContainerKind, ContainerSummary};

use crate::dialect;
use crate::loss::QifLossCode;
use crate::xml;

const DOCUMENT_ENTRY_NAME: &str = "document.qif";

// resource-cap: MAX_QIF_XML_BYTES = 2
pub(crate) const MAX_QIF_XML_BYTES: u64 = 64 * 1024 * 1024;

pub(crate) fn detect(prefix: View<'_>) -> Confidence {
    xml::detect_qif_xml(prefix.window())
}

pub(crate) fn detect_whole(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
) -> Result<Confidence, CodecError> {
    let bytes = root.window();
    match xml::detect_qif_xml(bytes) {
        Confidence::High => Ok(Confidence::High),
        Confidence::Medium => {
            if u64_from_index(bytes.len()) > MAX_QIF_XML_BYTES {
                return Ok(Confidence::No);
            }
            match xml::parse_qif_document(ctx, bytes) {
                Ok(_) => Ok(Confidence::High),
                Err(error @ (CodecError::ResourceLimit(_) | CodecError::Io(_))) => Err(error),
                Err(_) => Ok(Confidence::No),
            }
        }
        Confidence::Low | Confidence::No => Ok(Confidence::No),
    }
}

pub(crate) fn open(root: View<'_>) -> Result<View<'_>, CodecError> {
    if xml::detect_qif_xml(root.window()) == Confidence::No {
        return Err(CodecError::WrongFormat(
            "input is not an ISO 23952 QIF XML document".into(),
        ));
    }
    Ok(root)
}

pub(crate) fn summary(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
) -> Result<ContainerSummary, CodecError> {
    let view = open(root)?;
    let bytes = view.window();
    let size = u64_from_index(bytes.len());
    let mut losses = Vec::new();
    let mut notes = Vec::new();

    let (layers, doc_attributes) = if size <= MAX_QIF_XML_BYTES {
        match ctx.run_part(|| xml::parse_qif_document(ctx, bytes))? {
            Ok(doc) => {
                let (version, layers) = dialect::classify(
                    doc.version_qif.as_deref(),
                    doc.namespace.as_deref(),
                    doc.id_max.as_deref(),
                    &doc.sections,
                );
                if version.is_none() {
                    losses.push(QifLossCode::DialectUnverified.note(format!(
                        "QIF document declares an unrecognized or absent version ({}); decoded with qif:3.0 grammar",
                        doc.version_qif.as_deref().unwrap_or("unspecified")
                    )));
                }
                if doc.inventory_capped {
                    losses.push(
                        QifLossCode::InventoryCapped
                            .note("QIF document inventory reached decoder cardinality bounds"),
                    );
                }
                notes.push(format!(
                    "QIF version {}; dialect {}",
                    doc.version_qif.as_deref().unwrap_or("unspecified"),
                    layers.primary().dialect().as_str()
                ));
                let mut attrs = BTreeMap::new();
                if let Some(ver) = &doc.version_qif {
                    attrs.insert("qif.version".to_owned(), ver.clone());
                }
                if let Some(qpid) = &doc.qpid {
                    attrs.insert("qif.qpid".to_owned(), qpid.clone());
                }
                (layers, attrs)
            }
            Err(error) => {
                let probe = xml::probe_root_header(bytes);
                let (version, layers) = dialect::classify(
                    probe.version_qif.as_deref(),
                    probe.namespace.as_deref(),
                    probe.id_max.as_deref(),
                    &[],
                );
                if version.is_none() {
                    losses.push(
                        QifLossCode::DialectUnverified
                            .note("QIF document declares an unrecognized or absent version"),
                    );
                }
                losses.push(
                    QifLossCode::DocumentUnreadable
                        .note(format!("QIF XML document could not be parsed: {error}")),
                );
                (layers, BTreeMap::new())
            }
        }
    } else {
        let probe = xml::probe_root_header(bytes);
        let (_, layers) = dialect::classify(
            probe.version_qif.as_deref(),
            probe.namespace.as_deref(),
            probe.id_max.as_deref(),
            &[],
        );
        losses.push(
            QifLossCode::DocumentUnreadable.note("QIF XML document exceeds admission size bound"),
        );
        (layers, BTreeMap::new())
    };

    Ok(ContainerSummary::new(
        layers,
        ContainerKind::Flat,
        vec![ContainerEntry {
            name: DOCUMENT_ENTRY_NAME.to_owned(),
            role: ContainerRole::Document,
            storage: EntryStorage::Verbatim {
                label: VerbatimLabel::None,
                size: VerbatimSize::Exact(size),
            },
            attributes: doc_attributes,
        }],
        losses,
        notes,
    ))
}

pub(crate) fn insert_attribute(
    attributes: &mut BTreeMap<NonBlankString, String>,
    key: NonBlankString,
    value: String,
) {
    if !value.is_empty() {
        attributes.insert(key, value);
    }
}
