// SPDX-License-Identifier: Apache-2.0
//! Release-difference profiles, historical partition framing metadata,
//! `0x05221962` archive header parsing, and secondary global stream metadata
//! across Autodesk Revit releases 2008 through 2027+.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

pub(crate) mod archive;
pub(crate) mod elem_table_compat;
pub(crate) mod streams;

use crate::basic_file_info::BasicFileInfo;
use crate::schema::Schema;

/// Structural framing era derived from the file schema, `ElemTable` stride,
/// and partition header words rather than file extensions alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReleaseEra {
    /// Header word `4`: one gzip member per partition; channels 102/103 omit id.
    SingleMemberNoIds,
    /// Header word `5`: one gzip member per partition; channels 102/103 carry id.
    SingleMemberWithIds,
    /// Header word `6`: tagless segments with immediate checkback.
    TaglessSegments,
    /// Header words `7`/`8`/`9`: tagged segments, 28-byte `ElemTable`, 32-bit ids.
    TaggedSegments32,
    /// Header word `9`: tagged segments, 40-byte `ElemTable`, 64-bit ids.
    TaggedSegments64,
    /// Fallback when neither schema markers nor partition headers are readable.
    Unknown,
}

impl ReleaseEra {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::SingleMemberNoIds => "single_member_no_ids",
            Self::SingleMemberWithIds => "single_member_with_ids",
            Self::TaglessSegments => "tagless_segments",
            Self::TaggedSegments32 => "tagged_segments_32",
            Self::TaggedSegments64 => "tagged_segments_64",
            Self::Unknown => "unknown",
        }
    }
}

/// Complete capability profile for one opened Revit file, populated from the
/// file's own schema and container metadata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ReleaseProfile {
    pub(crate) release_year: Option<u32>,
    pub(crate) era: ReleaseEra,
}

impl ReleaseProfile {
    /// Derives release era from the parsed schema, optional `BasicFileInfo`,
    /// detected `Global/ElemTable` stride, and first partition header word.
    pub(crate) fn from_document(
        schema: &Schema,
        basic_info: Option<&BasicFileInfo>,
        elem_table_stride: usize,
        partition_header_word: Option<u32>,
    ) -> Self {
        let release_year = basic_info.and_then(|b| b.release_year);
        let has_segment_marker = schema.named("SegmentMarker").is_some();
        let elem_table_has_last_id_override = schema.named("ElemTable").is_some_and(|c| {
            c.fields
                .iter()
                .any(|f| f.name.as_ref() == "m_bLastElementIdOverride")
        });

        let era = if !has_segment_marker {
            match partition_header_word {
                Some(4) => ReleaseEra::SingleMemberNoIds,
                Some(5) => ReleaseEra::SingleMemberWithIds,
                Some(6) => ReleaseEra::TaglessSegments,
                _ => match release_year {
                    Some(2008) => ReleaseEra::SingleMemberNoIds,
                    Some(2009 | 2010) => ReleaseEra::SingleMemberWithIds,
                    Some(2011) => ReleaseEra::TaglessSegments,
                    _ => ReleaseEra::Unknown,
                },
            }
        } else if elem_table_stride >= 40
            || elem_table_has_last_id_override
            || (elem_table_stride == 0 && release_year.is_some_and(|y| y >= 2024))
        {
            ReleaseEra::TaggedSegments64
        } else {
            ReleaseEra::TaggedSegments32
        };

        Self { release_year, era }
    }
}

/// Checks whether a filename extension disagrees with the container's detected
/// document kind (for example a family stored with a `.rvt` extension).
pub(crate) fn extension_mismatch(
    declared_path: Option<&str>,
    has_project_info: bool,
    has_part_atom: bool,
) -> Option<(&'static str, &'static str)> {
    let path = declared_path?;
    let (_, ext) = path.rsplit_once('.')?;
    let is_fam_ext = ext.eq_ignore_ascii_case("rfa") || ext.eq_ignore_ascii_case("rft");
    let is_proj_ext = ext.eq_ignore_ascii_case("rvt") || ext.eq_ignore_ascii_case("rte");
    match (has_project_info, has_part_atom, is_proj_ext, is_fam_ext) {
        (false, true, true, false) => Some(("rvt/rte", "family")),
        (true, false, false, true) => Some(("rfa/rft", "project")),
        _ => None,
    }
}

/// Classifies whether a document is a template (`.rte` / `.rft`) from its
/// saved path extension.
pub(crate) fn is_template_path(path: Option<&str>) -> bool {
    let Some(path) = path else {
        return false;
    };
    path.rsplit_once('.')
        .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("rte") || ext.eq_ignore_ascii_case("rft"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema;
    use crate::test_support::SchemaBuilder;

    #[test]
    fn derives_era_from_schema_and_stride() {
        let mut sb = SchemaBuilder::new(true);
        let elem_rec = sb.add_class("ElemRec", 0, &[]);
        sb.add_class(
            "ElemTable",
            0,
            &[("m_elemArr", 0x0000_500e, Some(elem_rec))],
        );
        sb.add_class("Element", 0, &[]);
        sb.add_class("SegmentMarker", 0, &[]);
        let raw = sb.finish();
        let sch = schema::parse(None, &raw).unwrap().unwrap();
        let prof32 = ReleaseProfile::from_document(&sch, None, 28, Some(7));
        assert_eq!(prof32.era, ReleaseEra::TaggedSegments32);

        let prof64 = ReleaseProfile::from_document(&sch, None, 40, Some(9));
        assert_eq!(prof64.era, ReleaseEra::TaggedSegments64);
    }

    #[test]
    fn detects_extension_mismatch_and_templates() {
        assert_eq!(
            extension_mismatch(Some("C:\\x\\wrong.rvt"), false, true),
            Some(("rvt/rte", "family"))
        );
        assert_eq!(
            extension_mismatch(Some("C:\\x\\wrong.rfa"), true, false),
            Some(("rfa/rft", "project"))
        );
        assert_eq!(extension_mismatch(Some("C:\\x\\ok.rft"), false, true), None);
        assert!(is_template_path(Some("template.rte")));
        assert!(is_template_path(Some("family.RFT")));
        assert!(!is_template_path(Some("model.rvt")));
    }
}
