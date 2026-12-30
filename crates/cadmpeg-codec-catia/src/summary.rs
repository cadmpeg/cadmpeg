// SPDX-License-Identifier: Apache-2.0
//! The inspection summary of a container scan: its streams, the dialect that
//! admits it, and the admission of its product structure.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use cadmpeg_core::container::{CompressionMethod, ContainerRole, EntryStorage, VerbatimLabel};
use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::{CodecError, ContainerEntry};
use cadmpeg_ir::ContainerSummary;

use crate::container::{Extent, FinjplKind, LENGTH_PREFIXED_ASCII_HEADER};
use crate::families::scan::{notes, FamilyScan};

pub(crate) fn summarize(
    ctx: &DecodeContext<'_>,
    scan: &FamilyScan,
) -> Result<ContainerSummary, CodecError> {
    struct ExtentWords<'a>(&'a [Extent]);
    impl std::fmt::Display for ExtentWords<'_> {
        fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            for (index, extent) in self.0.iter().enumerate() {
                if index != 0 {
                    out.write_str(",")?;
                }
                write!(out, "0x{:08x}", extent.trailing_word)?;
            }
            Ok(())
        }
    }
    let mut entries = Vec::new();

    for (directory, dir) in [
        ("outer", scan.outer.as_ref()),
        ("inner", scan.inner.as_ref()),
    ] {
        let Some(dir) = dir else { continue };
        for d in &dir.descriptors {
            let mut attributes = BTreeMap::new();
            attributes.insert("directory".to_owned(), directory.to_string());
            attributes.insert("desc_offset".to_owned(), format!("{}", d.desc_offset));
            attributes.insert("extent_count".to_owned(), format!("{}", d.extents.len()));
            attributes.insert(
                "extent_words".to_owned(),
                format!("{}", ExtentWords(&d.extents)),
            );
            if directory == "outer" {
                if let Some(declaration) = scan
                    .outer_container_declarations
                    .iter()
                    .find(|declaration| declaration.stream_name == d.name)
                {
                    attributes.insert("container_class".to_owned(), declaration.class_name.clone());
                    attributes.insert(
                        "container_base_class".to_owned(),
                        declaration.base_class.clone(),
                    );
                    attributes.insert(
                        "container_ordinal".to_owned(),
                        format!("{}", declaration.ordinal),
                    );
                    attributes.insert(
                        "container_data_offset".to_owned(),
                        format!("{}", declaration.data_offset),
                    );
                }
            }
            let phys = d.logical_length();
            let name = if d.name.is_empty() {
                format!("{directory}-stream@{}", d.desc_offset)
            } else {
                d.name.clone()
            };
            entries.push(ContainerEntry {
                name,
                role: ContainerRole::Stream,
                storage: EntryStorage::verbatim(VerbatimLabel::None, phys),
                attributes,
            });
        }
    }
    if let Some(preview) = &scan.preview {
        let mut attributes = BTreeMap::new();
        if let Some(offset) = preview.file_offset {
            attributes.insert("file_offset".to_owned(), format!("{offset}"));
        }
        attributes.insert("width".to_owned(), format!("{}", preview.width));
        attributes.insert("height".to_owned(), format!("{}", preview.height));
        attributes.insert("components".to_owned(), format!("{}", preview.components));
        entries.push(ContainerEntry {
            name: "CATPreview#0".to_owned(),
            role: ContainerRole::Preview,
            storage: EntryStorage::Compressed {
                method: CompressionMethod::Jpeg,
                stored: Some(u64_from_index(preview.data.len())),
                expanded: None,
            },
            attributes,
        });
    }
    for reference in &scan.external_references {
        let mut attributes = BTreeMap::new();
        attributes.insert("file_offset".to_owned(), format!("{}", reference.offset));
        let storage = EntryStorage::framed_by(
            VerbatimLabel::None,
            reference.target.as_str().into(),
            LENGTH_PREFIXED_ASCII_HEADER.ok_or_else(|| {
                CodecError::InvalidInput("CATIA ASCII framing must be nonzero".into())
            })?,
        );
        let name = reference.target.clone();
        entries.push(ContainerEntry {
            name,
            role: ContainerRole::ExternalReference,
            storage,
            attributes,
        });
    }
    for (index, segment) in scan.finjpl_segments.iter().enumerate() {
        let mut attributes = BTreeMap::new();
        attributes.insert("file_offset".to_owned(), format!("{}", segment.range.start));
        attributes.insert(
            "type_word".to_owned(),
            format!("0x{:08x}", segment.type_word),
        );
        let family = match segment.kind() {
            FinjplKind::Storage => "storage",
            FinjplKind::ProjectFlags => "project-flags",
            FinjplKind::Other => "other",
        };
        attributes.insert("family".to_owned(), family.to_string());
        let name = match &segment.name {
            Some(name) => name.to_owned(),
            None => {
                format!("FINJPL#{index}")
            }
        };
        entries.push(ContainerEntry {
            name,
            role: ContainerRole::FinjplSegment,
            storage: EntryStorage::verbatim(
                VerbatimLabel::None,
                u64_from_index(
                    segment
                        .range
                        .end
                        .checked_sub(segment.range.start)
                        .ok_or_else(|| {
                            CodecError::malformed("CATIA FINJPL segment range inverted")
                        })?,
                ),
            ),
            attributes,
        });
    }

    let notes = notes(scan);

    let matched = crate::dialect::classify(scan, scan.variant)?;
    let mut losses = Vec::new();
    let outer_decl = scan
        .outer
        .as_ref()
        .map(|outer| (outer, scan.outer_container_declarations.as_slice()));
    let admission = crate::product::admission(ctx, scan.document_kind, &scan.data, outer_decl)?;
    let drawing_admission =
        crate::drawing::admission(ctx, scan.document_kind, &scan.data, outer_decl)?;
    if !matches!(
        drawing_admission,
        crate::drawing::DrawingAdmission::Transferred(_)
    ) {
        crate::product::record_losses(&mut losses, admission, scan.document_kind);
    }
    crate::drawing::record_losses(&mut losses, drawing_admission);
    if let Some(loss) = crate::dialect::dialect_loss(&matched) {
        losses.push(loss);
    }
    Ok(ContainerSummary::new(
        cadmpeg_core::dialect::DialectLayers::of(matched),
        cadmpeg_ir::ContainerKind::V5Cfv2,
        entries,
        losses,
        notes,
    ))
}
