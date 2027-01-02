// SPDX-License-Identifier: Apache-2.0
//! The Inventor compound container and the streams that it opens.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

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

/// A model file name that the search of a reference stream gives.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ReferenceModel {
    pub(crate) name: String,
    /// Present if the bytes of the name allow another start or end. Each count
    /// inside the name gives a shorter name: the number of first characters that
    /// it leaves out.
    pub(crate) doubt: Option<Vec<usize>>,
}

pub(crate) struct InventorContainer<'a> {
    pub(crate) snapshot: CompoundSnapshot<'a>,
    pub(crate) rse: RseInventory<'a>,
    pub(crate) property_sets: Vec<PropertySetDescriptor<'a>>,
    pub(crate) protein: ProteinState<'a>,
    pub(crate) ufrx: UfrxState<'a>,
    /// The model file names that the reference streams of a drawing or a
    /// presentation give. A name occurs once with each doubt and once without.
    pub(crate) reference_models: Vec<ReferenceModel>,
    /// A reference stream holds a model file extension whose name the search
    /// does not give.
    pub(crate) unread_reference_name: bool,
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
        let mut container = Self {
            snapshot,
            rse,
            property_sets,
            protein,
            ufrx,
            reference_models: Vec::new(),
            unread_reference_name: false,
            streams,
        };
        if matches!(
            container.document_kind(),
            DocumentKind::Drawing | DocumentKind::Presentation
        ) {
            container.read_reference_models(ctx)?;
        }
        container
            .streams
            .inventory_rest(&container.snapshot, |entry, bytes| {
                stream_part(entry, "compound-stream")(bytes)
            })?;
        Ok(container)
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

    /// Reads the Inventor model file names (`.ipt`, `.iam`, `.ipn`, `.idw`)
    /// from the reference streams (`RSeStorage/RefdFiles/*`, and `RefdFiles`,
    /// `ModelReferences` and `References` streams).
    fn read_reference_models(&mut self, ctx: &DecodeContext<'a>) -> Result<(), CodecError> {
        let mut seen = BTreeSet::new();
        let unread = &mut self.unread_reference_name;
        for entry in self.snapshot.entries() {
            let CompoundEntry::Stream(stream) = entry else {
                continue;
            };
            if !is_model_reference_stream(stream.path())
                || self.streams.failure(stream.id()).is_some()
            {
                continue;
            }
            let models = self.streams.read(
                ctx,
                &self.snapshot,
                stream,
                stream_part(stream, "compound-stream"),
                |view| {
                    let mut models = Vec::new();
                    for model in model_filenames(view.window()) {
                        let Some(model) = model else {
                            *unread = true;
                            continue;
                        };
                        if seen.insert((model.name.to_ascii_lowercase(), model.doubt.clone())) {
                            let name =
                                ctx.retain_text(&model.name, "retain Inventor reference name")?;
                            models.push(ReferenceModel { name, ..model });
                        }
                    }
                    Ok(models)
                },
            )?;
            self.reference_models.extend(models.into_iter().flatten());
        }
        Ok(())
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

fn is_valid_path_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '.' | '/' | '\\' | ':' | ' ' | '(' | ')')
}

/// The model file names in the UTF-16LE text of `bytes` at each alignment,
/// then those in its ASCII text. `None` is an extension whose name is not given.
fn model_filenames(bytes: &[u8]) -> impl Iterator<Item = Option<ReferenceModel>> + '_ {
    [0_usize, 1]
        .into_iter()
        .flat_map(move |alignment| {
            let (pairs, _) = bytes.get(alignment..).unwrap_or(&[]).as_chunks::<2>();
            names_in(pairs, |[low, high]| (*high == 0).then_some(*low))
        })
        .chain(names_in(bytes, |byte| Some(*byte)))
}

/// The model file names in the runs of path characters in `units`. `latin` reads
/// a unit below 256. A name has no doubt if no path can hold the units beside
/// its run and no character of it counts the rest of the run.
fn names_in<'a, T>(
    units: &'a [T],
    latin: impl Fn(&T) -> Option<u8> + Copy + 'a,
) -> impl Iterator<Item = Option<ReferenceModel>> + 'a {
    let read = move |unit: &T| {
        latin(unit)
            .map(char::from)
            .filter(|ch| is_valid_path_char(*ch))
    };
    let fits_path =
        move |unit: &T| latin(unit).is_none_or(|byte| byte >= b' ' && !b"\"*<>?|".contains(&byte));
    let mut before = None;
    units
        .split_inclusive(move |unit| read(unit).is_none())
        .filter_map(move |piece| {
            let after = piece.last().filter(|unit| read(unit).is_none());
            let cut_before = std::mem::replace(&mut before, after).is_some_and(fits_path);
            if !piece.iter().any(|unit| latin(unit) == Some(b'.')) {
                return None;
            }
            let text: String = piece.iter().filter_map(read).collect();
            let name = text.trim_matches(' ');
            let (mut is_name, mut unread) = (false, false);
            for (start, _) in name.match_indices('.') {
                let extension = name.get(start..).and_then(|rest| rest.split_at_checked(4));
                let Some((extension, next)) = extension else {
                    continue;
                };
                if is_model_extension(extension) && (start > 0 || cut_before) {
                    is_name = next.is_empty() && start > 0;
                    let number = next.strip_prefix(':').unwrap_or_default();
                    let label = number.starts_with(|ch: char| ch.is_ascii_digit());
                    unread |= !is_name && !label;
                }
            }
            let model = is_name.then(|| {
                let spaces = text.bytes().rev().take_while(|byte| *byte == b' ');
                let nul = after.and_then(latin).filter(|byte| *byte == 0);
                let tail = spaces.chain(nul).count();
                let mut shorter: Vec<_> = name
                    .bytes()
                    .enumerate()
                    .filter_map(|(index, count)| {
                        let (_, rest) = name.split_at_checked(index.checked_add(1)?)?;
                        let extra = usize::from(count).checked_sub(rest.len())?;
                        let reading = rest.trim_start();
                        (extra <= tail && reading.len() > 4)
                            .then(|| name.len().checked_sub(reading.len()))?
                    })
                    .collect();
                shorter.dedup();
                let doubtful = cut_before || after.is_some_and(fits_path) || !shorter.is_empty();
                ReferenceModel {
                    name: name.to_owned(),
                    doubt: doubtful.then_some(shorter),
                }
            });
            Some([unread.then_some(None), model.map(Some)])
        })
        .flatten()
        .flatten()
}

fn is_model_extension(text: &str) -> bool {
    [".ipt", ".iam", ".ipn", ".idw"]
        .iter()
        .any(|known| text.eq_ignore_ascii_case(known))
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
