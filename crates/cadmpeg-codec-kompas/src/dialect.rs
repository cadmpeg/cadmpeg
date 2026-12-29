// SPDX-License-Identifier: Apache-2.0
//! ASCON KOMPAS-3D source identity and dialect classification.

use cadmpeg_core::dialect::{DialectLayers, DialectMatch};
use cadmpeg_core::text::NonBlankString;

pub(crate) mod registry_ids;

use self::registry_ids::{KOMPAS_A3D_ZIP, KOMPAS_CDW_ZIP, KOMPAS_M3D_ZIP, KOMPAS_OLE2};

/// Document role inside a KOMPAS-3D container.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum KompasDocKind {
    Part,
    Assembly,
    Drawing,
}

impl KompasDocKind {
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Part => "part",
            Self::Assembly => "assembly",
            Self::Drawing => "drawing",
        }
    }

    pub(crate) const fn extension(self) -> &'static str {
        match self {
            Self::Part => "m3d",
            Self::Assembly => "a3d",
            Self::Drawing => "cdw",
        }
    }

    /// Parses common KOMPAS-3D XML/text document-type tokens (English, Russian,
    /// file extensions, and standard KOMPAS document type identifiers).
    pub(crate) fn from_token(raw: &str) -> Option<Self> {
        let trimmed = raw.trim().trim_start_matches('.');
        let lower = trimmed.to_ascii_lowercase();
        match lower.as_str() {
            "m3d" | "part" | "part3d" | "partdocument" | "ksdocumentpart" | "kompaspart"
            | "3dpart" => Some(Self::Part),
            "a3d" | "assembly" | "asm" | "assembly3d" | "assemblydocument"
            | "ksdocumentassembly" | "kompasassembly" | "3dassembly" => Some(Self::Assembly),
            "cdw" | "drawing" | "drw" | "drawing2d" | "drawingdocument" | "ksdocumentdrawing"
            | "kompasdrawing" | "2ddrawing" | "sheet" | "graphic" => Some(Self::Drawing),
            _ => {
                // Cyrillic document-type labels used by Russian-locale KOMPAS-3D exports.
                if trimmed == "Деталь" || trimmed == "деталь" || trimmed == "ДЕТАЛЬ"
                {
                    Some(Self::Part)
                } else if trimmed == "Сборка" || trimmed == "сборка" || trimmed == "СБОРКА"
                {
                    Some(Self::Assembly)
                } else if trimmed == "Чертеж"
                    || trimmed == "чертеж"
                    || trimmed == "Чертёж"
                    || trimmed == "чертёж"
                    || trimmed == "ЧЕРТЕЖ"
                    || trimmed == "ЧЕРТЁЖ"
                {
                    Some(Self::Drawing)
                } else if lower.contains("assembly") || lower.contains(".a3d") {
                    Some(Self::Assembly)
                } else if lower.contains("drawing") || lower.contains(".cdw") {
                    Some(Self::Drawing)
                } else if lower.contains("part") || lower.contains(".m3d") {
                    Some(Self::Part)
                } else {
                    None
                }
            }
        }
    }
}

/// Admitted ASCON KOMPAS-3D container dialects.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum KompasDialect {
    M3dZip,
    A3dZip,
    CdwZip,
    Ole2,
}

impl KompasDialect {
    pub(crate) const fn from_zip_kind(kind: KompasDocKind) -> Self {
        match kind {
            KompasDocKind::Part => Self::M3dZip,
            KompasDocKind::Assembly => Self::A3dZip,
            KompasDocKind::Drawing => Self::CdwZip,
        }
    }

    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::M3dZip => "kompas:m3d-zip",
            Self::A3dZip => "kompas:a3d-zip",
            Self::CdwZip => "kompas:cdw-zip",
            Self::Ole2 => "kompas:ole2",
        }
    }

    pub(crate) fn layers(
        self,
        declared: impl IntoIterator<Item = (NonBlankString, String)>,
    ) -> DialectLayers {
        let id = match self {
            Self::M3dZip => KOMPAS_M3D_ZIP,
            Self::A3dZip => KOMPAS_A3D_ZIP,
            Self::CdwZip => KOMPAS_CDW_ZIP,
            Self::Ole2 => KOMPAS_OLE2,
        };
        let mut matched = DialectMatch::admitted(id);
        for (key, value) in declared {
            if !value.is_empty() {
                matched = matched.with_declared_entry(key, &value);
            }
        }
        DialectLayers::of(matched)
    }
}
