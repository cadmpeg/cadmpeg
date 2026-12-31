// SPDX-License-Identifier: Apache-2.0
//! Typed ISO 14739-1 PRC document model shared across reader and lowering
//! modules. No CADIR mapping lives here.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

pub(crate) mod common;
pub(crate) mod geom;
pub(crate) mod geomz;
pub(crate) mod globals;
pub(crate) mod tess;
pub(crate) mod tree;

use crate::bits::schema::SchemaEntry;
pub(crate) use common::Uuid128;
pub(crate) use geom::{FileStructureExtraGeometry, FileStructureGeometry};
pub(crate) use globals::FileStructureGlobals;
pub(crate) use tess::FileStructureTessellation;
pub(crate) use tree::{FileStructureTree, ModelFileData};

/// Completion status of one inflated ISO 14739-1 section.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SectionReadReport {
    /// Zero-based file structure index, or `None` for `ModelFileData`.
    pub(crate) file_structure: Option<usize>,
    /// Section name (`globals`, `tree`, `tessellation`, `geometry`,
    /// `extra-geometry`, or `model-file`).
    pub(crate) section: &'static str,
    /// Total bits in the inflated section buffer.
    pub(crate) total_bits: usize,
    /// Bits consumed by the reader.
    pub(crate) consumed_bits: usize,
    /// Remaining unread bits when any trailing bit is non-zero; `0` means
    /// clean end-of-section (only zero padding left).
    pub(crate) trailing_nonzero_bits: usize,
    /// Error message when reading stopped before finishing the section.
    pub(crate) error: Option<String>,
}

impl SectionReadReport {
    /// Report for a section whose bits could not be reached.
    pub(crate) fn failed(
        file_structure: Option<usize>,
        section: &'static str,
        error: String,
    ) -> Self {
        Self {
            file_structure,
            section,
            total_bits: 0,
            consumed_bits: 0,
            trailing_nonzero_bits: 0,
            error: Some(error),
        }
    }

    /// Returns true when the section read with no error and only zero padding
    /// left at the end.
    pub(crate) fn is_clean_eof(&self) -> bool {
        self.error.is_none() && self.trailing_nonzero_bits == 0
    }
}

/// Decoded contents of one PRC `FileStructure`.
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct PrcFileStructure {
    /// Unique identifier from the global file header.
    pub(crate) uuid: Uuid128,
    /// Local minimal reader version from `FileStructureHeader`.
    pub(crate) minimal_version_for_read: u32,
    /// Local authoring version from `FileStructureHeader`.
    pub(crate) authoring_version: u32,
    /// Byte ranges `(offset, size)` of auxiliary uncompressed files in the
    /// local header (for example embedded pictures).
    pub(crate) uncompressed_files: Vec<(usize, u32)>,
    /// Schema extension entries from the start of `FileStructureGlobals`.
    pub(crate) schema: Vec<SchemaEntry>,
    /// Decoded `FileStructureGlobals` (`303`), when present and readable.
    pub(crate) globals: Option<FileStructureGlobals>,
    /// Decoded `FileStructureTree` (`304`), when present and readable.
    pub(crate) tree: Option<FileStructureTree>,
    /// Decoded `FileStructureTessellation` (`305`), when present and readable.
    pub(crate) tessellation: Option<FileStructureTessellation>,
    /// Decoded `FileStructureGeometry` (`306`), when present and readable.
    pub(crate) geometry: Option<FileStructureGeometry>,
    /// Decoded `FileStructureExtraGeometry` (`307`), when present and readable.
    pub(crate) extra_geometry: Option<FileStructureExtraGeometry>,
}

/// Decoded contents of one complete ISO 14739-1 PRC stream.
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct PrcStreamModel {
    /// Global `minimal_version_for_read` header field.
    pub(crate) minimal_version_for_read: u32,
    /// Global `authoring_version` header field.
    pub(crate) authoring_version: u32,
    /// Global file-structure UUID.
    pub(crate) file_structure_uuid: Uuid128,
    /// Global authoring application UUID.
    pub(crate) application_uuid: Uuid128,
    /// Byte ranges `(offset, size)` of global uncompressed auxiliary files.
    pub(crate) uncompressed_files: Vec<(usize, u32)>,
    /// Ordered file structures.
    pub(crate) file_structures: Vec<PrcFileStructure>,
    /// Schema extension entries from the start of `ModelFileData`.
    pub(crate) model_file_schema: Vec<SchemaEntry>,
    /// Decoded `ModelFileData` (`301`), when present and readable.
    pub(crate) model_file: Option<ModelFileData>,
    /// Per-section read status and trailing-bit verification reports.
    pub(crate) sections: Vec<SectionReadReport>,
}
