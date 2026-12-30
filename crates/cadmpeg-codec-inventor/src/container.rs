// SPDX-License-Identifier: Apache-2.0
//! The Inventor compound container and the streams that it opens.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeSet;

use cadmpeg_container::compound::ledger::StreamLedger;
use cadmpeg_container::compound::{
    CompoundClassId, CompoundEntry, CompoundPaths, CompoundSnapshot, CompoundStreamId,
};
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::unknown::part::GivenUpPart;

use crate::external_reference::{parse as parse_ufrx, UfrxState};
use crate::property_set::{
    inventory as property_set_inventory, is_property_set_name, PropertySetDescriptor,
    PropertySetState,
};
use crate::protein::{parse as parse_protein, ProteinState};
use crate::rse::{database_band, DocumentKind, RseInventory, SegmentMetaState};

use crate::streams::stream_part;

/// Public Autodesk Inventor Part (`.ipt`) document class GUID
/// `{4D29B490-49B2-11D0-93C3-7E0706000000}`.
pub(crate) const INVENTOR_PART_CLASS: CompoundClassId = CompoundClassId::from_guid(
    0x4d29_b490,
    0x49b2,
    0x11d0,
    [0x93, 0xc3, 0x7e, 0x07, 0x06, 0x00, 0x00, 0x00],
);

/// Public Autodesk Inventor Assembly (`.iam`) document class GUID
/// `{E60F81E1-49B3-11D0-93C3-7E0706000000}`.
pub(crate) const INVENTOR_ASSEMBLY_CLASS: CompoundClassId = CompoundClassId::from_guid(
    0xe60f_81e1,
    0x49b3,
    0x11d0,
    [0x93, 0xc3, 0x7e, 0x07, 0x06, 0x00, 0x00, 0x00],
);

/// Public Autodesk Inventor Drawing (`.idw`) document class GUID
/// `{BBF9FDF1-52DC-11D0-8C04-0800090BE8EC}`.
pub(crate) const INVENTOR_DRAWING_CLASS: CompoundClassId = CompoundClassId::from_guid(
    0xbbf9_fdf1,
    0x52dc,
    0x11d0,
    [0x8c, 0x04, 0x08, 0x00, 0x09, 0x0b, 0xe8, 0xec],
);

/// Public Autodesk Inventor Presentation (`.ipn`) document class GUID
/// `{76283A80-50DD-11D3-A7E3-00C04F79D7BC}`.
pub(crate) const INVENTOR_PRESENTATION_CLASS: CompoundClassId = CompoundClassId::from_guid(
    0x7628_3a80,
    0x50dd,
    0x11d3,
    [0xa7, 0xe3, 0x00, 0xc0, 0x4f, 0x79, 0xd7, 0xbc],
);

const DRAWING_SUBTYPE_GUID: &str = "bbf9fdf1-52dc-11d0-8c04-0800090be8ec";
const PRESENTATION_SUBTYPE_GUID: &str = "76283a80-50dd-11d3-a7e3-00c04f79d7bc";

const FMTID_DESIGN_TRACKING: [u8; 16] = [
    0x0f, 0x3f, 0x85, 0x32, 0x44, 0x34, 0xd1, 0x11, 0x9e, 0x93, 0x00, 0x60, 0xb0, 0x3c, 0x1c, 0xa6,
];

const REFERENCE_STREAM_READ_LIMIT: usize = 262_144;

pub(crate) fn is_inventor_class(class: CompoundClassId) -> bool {
    matches!(
        class,
        INVENTOR_PART_CLASS
            | INVENTOR_ASSEMBLY_CLASS
            | INVENTOR_DRAWING_CLASS
            | INVENTOR_PRESENTATION_CLASS
    )
}

pub(crate) fn is_companion_class(class: CompoundClassId) -> bool {
    matches!(class, INVENTOR_DRAWING_CLASS | INVENTOR_PRESENTATION_CLASS)
}

/// Formats a non-zero CFB root CLSID in canonical lowercase GUID form.
pub(crate) fn format_class_id(class: CompoundClassId) -> Option<String> {
    let b = class.to_bytes();
    if b == [0; 16] {
        return None;
    }
    Some(format!(
        "{{{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}}}",
        b[3], b[2], b[1], b[0],
        b[5], b[4],
        b[7], b[6],
        b[8], b[9],
        b[10], b[11], b[12], b[13], b[14], b[15],
    ))
}

pub(crate) fn is_inventor_property_stream(path: &str) -> bool {
    if path.contains('/') {
        return false;
    }
    let Some(rest) = path.strip_prefix('\u{5}') else {
        return false;
    };
    rest.eq_ignore_ascii_case("Design Tracking Properties")
        || rest.eq_ignore_ascii_case("Design Tracking Control")
        || rest.eq_ignore_ascii_case("Inventor Summary Information")
        || rest.eq_ignore_ascii_case("Inventor Document Summary Information")
        || rest.eq_ignore_ascii_case("Inventor User Defined Properties")
        || rest.eq_ignore_ascii_case("{32853F0F-3444-11D1-9E93-0060B03C1CA6}")
}

pub(crate) fn has_drawing_path_marker(path: &str) -> bool {
    path.split('/').any(|component| {
        let lower = component.to_ascii_lowercase();
        matches!(
            lower.as_str(),
            "dldoc" | "dldocdc" | "dlsheet" | "drawing" | "drawingdocument" | "idw"
        ) || lower.starts_with("dldoc")
            || lower.starts_with("dlsheet")
    })
}

pub(crate) fn has_presentation_path_marker(path: &str) -> bool {
    path.split('/').any(|component| {
        let lower = component.to_ascii_lowercase();
        matches!(
            lower.as_str(),
            "presentation"
                | "presentationdocument"
                | "ipn"
                | "ipndoc"
                | "dxdoc"
                | "dxdocdc"
                | "storyboards"
                | "tweaks"
        ) || lower.starts_with("dxdoc")
            || lower.starts_with("ipndoc")
    })
}

fn has_companion_corroboration(path: &str) -> bool {
    path.eq_ignore_ascii_case("UFRxDoc")
        || is_inventor_property_stream(path)
        || has_drawing_path_marker(path)
        || has_presentation_path_marker(path)
}

pub(crate) struct InventorContainer<'a> {
    pub(crate) snapshot: CompoundSnapshot<'a>,
    pub(crate) rse: RseInventory<'a>,
    pub(crate) property_sets: Vec<PropertySetDescriptor<'a>>,
    pub(crate) protein: ProteinState<'a>,
    pub(crate) ufrx: UfrxState<'a>,
    pub(crate) streams: StreamLedger<'a>,
}

impl<'a> InventorContainer<'a> {
    pub(crate) fn open(ctx: &DecodeContext<'a>, root: View<'a>) -> Result<Self, CodecError> {
        let snapshot = CompoundSnapshot::new(ctx, root)?;
        let has_rse = matches!(
            snapshot.entry("RSeStorage"),
            Some(CompoundEntry::Storage(_))
        );
        let corroborated_companion = is_companion_class(snapshot.root_class())
            && snapshot
                .entries()
                .iter()
                .any(|entry| has_companion_corroboration(entry.path()));
        if !has_rse && !corroborated_companion {
            return Err(CodecError::WrongFormat(
                "not an Inventor document: the compound file has no RSeStorage storage".into(),
            ));
        }
        let mut streams = StreamLedger::default();
        let rse = RseInventory::build(ctx, &snapshot, &mut streams)?;
        let protein = parse_protein(ctx, &snapshot, &mut streams)?;
        let ufrx = parse_ufrx(ctx, &snapshot, &mut streams, &rse.document_kind())?;
        let property_sets = property_set_inventory(ctx, &snapshot, &mut streams)?;
        streams.inventory_rest(&snapshot, |entry, bytes| {
            stream_part(entry, "compound-stream")(bytes)
        })?;
        Ok(Self {
            snapshot,
            rse,
            property_sets,
            protein,
            ufrx,
            streams,
        })
    }

    pub(crate) fn document_kind(&self) -> DocumentKind {
        let from_rse = self.rse.document_kind();
        if from_rse != DocumentKind::Unknown {
            return from_rse;
        }
        match self.snapshot.root_class() {
            INVENTOR_DRAWING_CLASS => return DocumentKind::Drawing,
            INVENTOR_PRESENTATION_CLASS => return DocumentKind::Presentation,
            _ => {}
        }
        if let Some(kind) = self.document_kind_from_properties() {
            return kind;
        }
        let has_drawing = self
            .snapshot
            .entries()
            .iter()
            .any(|entry| has_drawing_path_marker(entry.path()));
        let has_presentation = self
            .snapshot
            .entries()
            .iter()
            .any(|entry| has_presentation_path_marker(entry.path()));
        match (has_drawing, has_presentation) {
            (true, false) => DocumentKind::Drawing,
            (false, true) => DocumentKind::Presentation,
            _ => DocumentKind::Unknown,
        }
    }

    fn document_kind_from_properties(&self) -> Option<DocumentKind> {
        let mut drawing = false;
        let mut presentation = false;
        for descriptor in &self.property_sets {
            if !is_property_set_name(&descriptor.path) {
                continue;
            }
            let PropertySetState::Parsed(stream) = &descriptor.state else {
                continue;
            };
            for section in stream.sections.iter().flatten() {
                if section.fmtid != FMTID_DESIGN_TRACKING {
                    continue;
                }
                for property in &section.properties {
                    let Some(scalar) = property.scalar.as_deref() else {
                        continue;
                    };
                    match property.id {
                        31 => {
                            let trimmed =
                                scalar.trim().trim_start_matches('{').trim_end_matches('}');
                            if trimmed.eq_ignore_ascii_case(DRAWING_SUBTYPE_GUID) {
                                drawing = true;
                            } else if trimmed.eq_ignore_ascii_case(PRESENTATION_SUBTYPE_GUID) {
                                presentation = true;
                            }
                        }
                        32 => {
                            let lower = scalar.trim().to_ascii_lowercase();
                            if matches!(lower.as_str(), "drawing" | "inventor drawing") {
                                drawing = true;
                            } else if matches!(
                                lower.as_str(),
                                "presentation" | "inventor presentation"
                            ) {
                                presentation = true;
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
        match (drawing, presentation) {
            (true, false) => Some(DocumentKind::Drawing),
            (false, true) => Some(DocumentKind::Presentation),
            _ => None,
        }
    }

    /// Extracts deduplicated Inventor model filenames (`.ipt`, `.iam`, `.ipn`,
    /// `.idw`) from dedicated OLE2 reference streams (`RSeStorage/RefdFiles/*`
    /// or `RefdFiles` / `ModelReferences` / `References` streams).
    pub(crate) fn referenced_stream_models(
        &self,
        ctx: &DecodeContext<'_>,
    ) -> Result<Vec<String>, CodecError> {
        let mut seen = BTreeSet::new();
        let mut results = Vec::new();
        for entry in self.snapshot.entries() {
            let CompoundEntry::Stream(stream) = entry else {
                continue;
            };
            if !is_model_reference_stream(stream.path()) {
                continue;
            }
            if stream.logical_size() == 0
                || stream.logical_size()
                    > cadmpeg_core::decode::u64_from_index(REFERENCE_STREAM_READ_LIMIT)
            {
                continue;
            }
            let Some(view) = cadmpeg_core::error::readable(self.snapshot.open(ctx, stream))? else {
                continue;
            };
            for candidate in extract_model_filenames(view.window()) {
                let key = candidate.to_ascii_lowercase();
                if seen.insert(key) {
                    results.push(candidate);
                }
            }
        }
        Ok(results)
    }

    pub(crate) fn give_ups(
        &self,
        ctx: &DecodeContext<'_>,
        inspect: bool,
    ) -> Result<Vec<GivenUpPart>, CodecError> {
        let mut parts = self.streams.give_ups(ctx, inspect)?;
        for segment in &self.rse.segments {
            if let SegmentMetaState::Parsed(meta) = &segment.meta {
                parts.extend(meta.tables.block_table.give_up(ctx, inspect)?);
                parts.extend(meta.tables.type_table.give_up(ctx, inspect)?);
                for reference in &meta.tables.references {
                    parts.extend(reference.outcome.give_up(ctx, inspect)?);
                }
            }
        }
        Ok(parts)
    }
}

fn is_model_reference_stream(path: &str) -> bool {
    let mut components = path.split('/');
    if components
        .next()
        .is_some_and(|name| name.eq_ignore_ascii_case("RSeStorage"))
        && components
            .next()
            .is_some_and(|name| name.eq_ignore_ascii_case("RefdFiles"))
        && components.next().is_some()
    {
        return true;
    }
    let leaf = path.rsplit('/').next().unwrap_or(path);
    leaf.eq_ignore_ascii_case("RefdFiles")
        || leaf.eq_ignore_ascii_case("ModelReferences")
        || leaf.eq_ignore_ascii_case("References")
}

fn has_inventor_model_extension(value: &str) -> bool {
    value.rsplit_once('.').is_some_and(|(stem, ext)| {
        !stem.is_empty()
            && (ext.eq_ignore_ascii_case("ipt")
                || ext.eq_ignore_ascii_case("iam")
                || ext.eq_ignore_ascii_case("ipn")
                || ext.eq_ignore_ascii_case("idw"))
    })
}

fn is_valid_path_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '.' | '/' | '\\' | ':' | ' ' | '(' | ')')
}

fn extract_model_filenames(bytes: &[u8]) -> Vec<String> {
    let mut found = Vec::new();
    // 1. Scan NUL-separated or length-bounded UTF-16LE runs.
    for alignment in [0_usize, 1] {
        let mut units = Vec::new();
        for pair in bytes.get(alignment..).unwrap_or(&[]).chunks_exact(2) {
            let unit = u16::from(pair[0]) | (u16::from(pair[1]) << 8);
            if let Some(ch) = char::from_u32(u32::from(unit)).filter(|ch| is_valid_path_char(*ch)) {
                units.push(ch);
            } else {
                collect_model_candidate(&units, &mut found);
                units.clear();
            }
        }
        collect_model_candidate(&units, &mut found);
    }
    // 2. Scan ASCII / UTF-8 runs.
    let mut ascii = Vec::new();
    for &byte in bytes {
        let ch = char::from(byte);
        if byte.is_ascii() && is_valid_path_char(ch) {
            ascii.push(ch);
        } else {
            collect_model_candidate(&ascii, &mut found);
            ascii.clear();
        }
    }
    collect_model_candidate(&ascii, &mut found);
    found
}

fn collect_model_candidate(chars: &[char], out: &mut Vec<String>) {
    if chars.len() < 5 {
        return;
    }
    let text: String = chars.iter().collect();
    let trimmed = text.trim();
    if has_inventor_model_extension(trimmed) {
        out.push(trimmed.to_owned());
    }
}

pub(crate) fn deviation_losses(
    snapshot: &CompoundSnapshot<'_>,
    given_up: &[CompoundStreamId],
) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    snapshot
        .deviation_notes(|id| given_up.contains(&id))
        .map(|note| crate::loss::InventorLossCode::ContainerNoncanonical.note(note))
        .collect()
}

pub(crate) fn has_inventor_evidence(paths: &CompoundPaths, root_class: CompoundClassId) -> bool {
    if paths.has("RSeStorage") {
        return is_inventor_class(root_class)
            || paths.any(|path| {
                path.eq_ignore_ascii_case("RSeStorage/RSeSegInfo")
                    || path.eq_ignore_ascii_case("RSeStorage/RSeDbRevisionInfo")
                    || database_band(path).is_some()
                    || has_companion_corroboration(path)
            });
    }
    is_companion_class(root_class) && paths.any(has_companion_corroboration)
}

#[cfg(test)]
mod tests;
