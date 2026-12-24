// SPDX-License-Identifier: Apache-2.0
//! `SolidCraft` dialect identity: which registry row a file is, and how it was
//! admitted.
//!
//! The discriminants are the encoding (a version 1 container or a plain JSON
//! document), the container marker, the document format number, and
//! `format_pending`. [`classify`] is the single construction path for a
//! [`DialectMatch`] in this codec.

use cadmpeg_core::dialect::{DialectId, DialectMatch, Grammar};
use cadmpeg_ir::report::loss::LossNote;

use crate::document::{Header, Tag};
use crate::loss::SolidcraftLossCode;
use crate::package::Marker;

#[path = "dialect/registry_ids.rs"]
pub(crate) mod registry_ids;
pub(crate) use self::registry_ids::*;

/// The synthesis catalog: the two current dialects the builder generates. The
/// first is the default of a source-less model. Preserving a source in any
/// other dialect is not listed here: an inherited target replays it.
pub(crate) const TARGETS: &[cadmpeg_core::target::TargetDescriptor] = &[
    cadmpeg_core::target::TargetDescriptor {
        id: SOLIDCRAFT_CONTAINER_1_V87,
        aliases: &[],
    },
    cadmpeg_core::target::TargetDescriptor {
        id: SOLIDCRAFT_JSON_V87,
        aliases: &[],
    },
];

/// The newest released design format.
pub(crate) const CURRENT_FORMAT: u32 = 87;

/// Key of the container marker format in [`DialectMatch::declared`].
const DECLARED_CONTAINER_FORMAT: &str = "container_format";
/// Key of the document format tag in [`DialectMatch::declared`].
const DECLARED_DOCUMENT_FORMAT: &str = "document_format";
/// Key of the `format_pending` names in [`DialectMatch::declared`].
const DECLARED_FORMAT_PENDING: &str = "format_pending";

/// The encoding of a design file.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Encoding<'a> {
    /// A plain JSON document.
    Json,
    /// A ZIP container with this marker.
    Container(&'a Marker),
}

/// The document format band of a design document.
enum Band {
    Current,
    V57,
    V58To86,
    Earlier,
    /// Format 58 with the pending changes admitted by the earlier reader.
    Pending,
}

/// The changes `SolidCraft` lists as pending after format 57. A design of the
/// format 58 admits only when every change it lists is one of these, so an
/// unknown change keeps the file in the unknown row.
const KNOWN_PENDING: &[&str] = &[
    "bounding-solid-side-margins",
    "joint-lateral-offsets",
    "move-rotate-about-edge",
    "render-coat-flakes",
    "sketch-3d-constraints",
    "sketch-3d-dimensions",
    "sketch-3d-relations",
    "sketch-reference-placements",
    "step-import-solid-items",
    "surface-sweep-exact-spline-path",
    "whole-profile-holes-share-a-curve",
];

impl Encoding<'_> {
    /// The registry row of a design with a document of `band`.
    fn row(self, band: &Band) -> DialectId {
        match (self, band) {
            (Self::Container(_), Band::Current) => SOLIDCRAFT_CONTAINER_1_V87,
            (Self::Container(_), Band::V57) => SOLIDCRAFT_CONTAINER_1_V57,
            (Self::Container(_), Band::V58To86) => SOLIDCRAFT_CONTAINER_1_V58_86,
            (Self::Container(_), Band::Earlier) => SOLIDCRAFT_CONTAINER_1_V1_56,
            (Self::Container(_), Band::Pending) => SOLIDCRAFT_CONTAINER_1_V58_PENDING,
            (Self::Json, Band::Current) => SOLIDCRAFT_JSON_V87,
            (Self::Json, Band::V57) => SOLIDCRAFT_JSON_V57,
            (Self::Json, Band::V58To86) => SOLIDCRAFT_JSON_V58_86,
            (Self::Json, Band::Earlier) => SOLIDCRAFT_JSON_V1_56,
            (Self::Json, Band::Pending) => SOLIDCRAFT_JSON_V58_PENDING,
        }
    }
}

/// Why no registry row states a design, and the band whose rules read its
/// document where one does.
struct Unknown {
    reason: String,
    read_as: Option<Band>,
}

impl Unknown {
    /// A design that no document band reads.
    fn residual(reason: impl Into<String>) -> Self {
        Self {
            reason: reason.into(),
            read_as: None,
        }
    }
}

fn band(header: &Header) -> Result<Band, Unknown> {
    let version = header.tag.version();
    // The upgrade ends at the newest released format, so a later document is
    // read as that one.
    let released = version.map(|version| match version {
        ..57 => Band::Earlier,
        57 => Band::V57,
        58..CURRENT_FORMAT => Band::V58To86,
        CURRENT_FORMAT.. => Band::Current,
    });
    if !header.pending.is_empty() {
        let known = header
            .pending
            .iter()
            .all(|name| KNOWN_PENDING.contains(&name.as_str()));
        if known && version == Some(58) {
            return Ok(Band::Pending);
        }
        return Err(Unknown {
            reason: format!(
                "the document lists changes past its format in format_pending: {}",
                header.pending.join(", ")
            ),
            read_as: released,
        });
    }
    match (version, released) {
        (Some(..=CURRENT_FORMAT), Some(band)) => Ok(band),
        (Some(version), read_as) => Err(Unknown {
            reason: format!(
                "the document declares format {version}, past the newest released format \
                 {CURRENT_FORMAT}"
            ),
            read_as,
        }),
        (None, _) => Err(Unknown::residual("the document declares no design format")),
    }
}

/// Classifies a design file from its encoding and its document header, with
/// the loss of a file that no registry row states.
pub(crate) fn classify(
    encoding: Encoding<'_>,
    header: Option<&Header>,
) -> (DialectMatch, Option<LossNote>) {
    let selected = match (encoding, header) {
        (Encoding::Container(Marker::Drawing), _) => Ok(SOLIDCRAFT_DRAWING_CONTAINER_1),
        (Encoding::Container(Marker::Other(text)), _) => Err(Unknown::residual(format!(
            "the container marker {text:?} is not a version 1 marker"
        ))),
        (Encoding::Container(Marker::Absent), _) => Err(Unknown::residual(
            "the container has no container.json marker",
        )),
        (
            Encoding::Container(Marker::Design | Marker::DraftDesign) | Encoding::Json,
            Some(header),
        ) => band(header).map(|band| encoding.row(&band)),
        (Encoding::Container(Marker::Design | Marker::DraftDesign), None) => Err(
            Unknown::residual("the container has no readable design document"),
        ),
        (Encoding::Json, None) => Err(Unknown::residual("the document is unreadable")),
    };
    let declare = |mut matched: DialectMatch| {
        if let Encoding::Container(marker) = encoding {
            if let Some(format) = marker.declared() {
                matched = matched.with_declared_entry(
                    cadmpeg_core::nonblank_const!(DECLARED_CONTAINER_FORMAT),
                    format,
                );
            }
        }
        if let Some(header) = header {
            let tag = match &header.tag {
                Tag::Untagged => None,
                Tag::Design { prefix, version } => Some(match prefix {
                    crate::document::TagPrefix::Solidcraft => {
                        format!("{}{version}", crate::document::FORMAT_PREFIX)
                    }
                    crate::document::TagPrefix::Solvecraft => {
                        format!("{}{version}", crate::document::LEGACY_FORMAT_PREFIX)
                    }
                }),
                Tag::Other(text) => Some(text.clone()),
            };
            if let Some(tag) = tag {
                matched = matched.with_declared_entry(
                    cadmpeg_core::nonblank_const!(DECLARED_DOCUMENT_FORMAT),
                    &tag,
                );
            }
            if !header.pending.is_empty() {
                matched = matched.with_declared_entry(
                    cadmpeg_core::nonblank_const!(DECLARED_FORMAT_PENDING),
                    &header.pending.join(","),
                );
            }
        }
        matched
    };
    let (matched, loss) = match selected {
        Ok(row) => (DialectMatch::admitted(row), None),
        Err(Unknown {
            reason,
            read_as: Some(band),
        }) => {
            let row = encoding.row(&band);
            let text = format!("{reason}; the document was read with the grammar of {row}");
            (
                DialectMatch::unverified(SOLIDCRAFT_UNKNOWN, Grammar::of(&row)),
                Some(text),
            )
        }
        Err(Unknown {
            reason,
            read_as: None,
        }) => (
            DialectMatch::residual(SOLIDCRAFT_UNKNOWN),
            Some(format!(
                "{reason}; the file was read without a declared document grammar"
            )),
        ),
    };
    (
        declare(matched),
        loss.map(|text| SolidcraftLossCode::SourceDialectUnverified.note(text)),
    )
}

#[cfg(test)]
mod tests {
    use cadmpeg_core::dialect::Admission;
    use cadmpeg_core::json;

    use super::{
        classify, Encoding, SOLIDCRAFT_CONTAINER_1_V1_56, SOLIDCRAFT_CONTAINER_1_V57,
        SOLIDCRAFT_DRAWING_CONTAINER_1, SOLIDCRAFT_JSON_V1_56, SOLIDCRAFT_JSON_V57,
        SOLIDCRAFT_JSON_V87, SOLIDCRAFT_UNKNOWN,
    };
    use crate::document::Header;
    use crate::package::Marker;

    fn header(value: &serde_json::Value) -> Header {
        let text = value.to_string();
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let (ctx, root) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
            text.as_bytes(),
            &arena,
            &cadmpeg_core::decode::DecodePolicy::default(),
        )
        .unwrap();
        let document = crate::document::parse(&ctx, root).unwrap();
        ctx.finish_session().unwrap();
        document.header
    }

    #[test]
    fn rows_follow_encoding_and_format_band() {
        let current = header(&json!({"format": "solidcraft/57", "features": []}));
        let earlier = header(&json!({"format": "solvecraft/13", "features": []}));
        let untagged = header(&json!({"features": []}));
        for (encoding, header, dialect) in [
            (
                Encoding::Container(&Marker::Design),
                &current,
                SOLIDCRAFT_CONTAINER_1_V57,
            ),
            (
                Encoding::Container(&Marker::DraftDesign),
                &earlier,
                SOLIDCRAFT_CONTAINER_1_V1_56,
            ),
            (Encoding::Json, &current, SOLIDCRAFT_JSON_V57),
            (Encoding::Json, &untagged, SOLIDCRAFT_JSON_V1_56),
            (
                Encoding::Container(&Marker::Drawing),
                &current,
                SOLIDCRAFT_DRAWING_CONTAINER_1,
            ),
        ] {
            let (matched, loss) = classify(encoding, Some(header));
            assert!(loss.is_none());
            assert_eq!(matched.dialect(), &dialect);
            assert_eq!(matched.admission(), &Admission::Admitted);
        }
    }

    #[test]
    fn newer_pending_and_foreign_files_are_unknown_and_name_a_borrowed_grammar() {
        let newer = header(&json!({"format": "solidcraft/88", "features": []}));
        let pending = header(&json!({
            "format": "solidcraft/57",
            "format_pending": ["a-change"],
            "features": []
        }));
        let foreign = header(&json!({"format": "another/1"}));
        let other_marker = Marker::Other("{\"format\":\"solidcraft-container/2\"}".into());
        for (encoding, header, using) in [
            (Encoding::Json, Some(&newer), Some(SOLIDCRAFT_JSON_V87)),
            (
                Encoding::Container(&Marker::Design),
                Some(&pending),
                Some(SOLIDCRAFT_CONTAINER_1_V57),
            ),
            (Encoding::Json, Some(&foreign), None),
            (Encoding::Container(&other_marker), Some(&newer), None),
            (Encoding::Container(&Marker::Absent), None, None),
            (Encoding::Json, None, None),
        ] {
            let (matched, loss) = classify(encoding, header);
            let text = loss.expect("an unknown design is charged").message;
            assert_eq!(matched.dialect(), &SOLIDCRAFT_UNKNOWN);
            assert_eq!(matched.using(), using);
            match using {
                Some(row) => assert!(text.ends_with(row.as_str()), "{text}"),
                None => {
                    assert_eq!(matched.admission(), &Admission::Residual);
                    assert!(
                        text.ends_with("without a declared document grammar"),
                        "{text}"
                    );
                }
            }
        }
    }
}
