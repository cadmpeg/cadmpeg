// SPDX-License-Identifier: Apache-2.0
//! `IronCAD` 2D drawing (`.icd`) container inspection and metadata decode.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_container::compound::ledger::StreamLedger;
use cadmpeg_container::compound::{CompoundEntry, CompoundSnapshot};
use cadmpeg_core::decode::{u64_from_index, DecodeContext, View};
use cadmpeg_core::text::{attribute_text_checked, NonBlankString};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{DecodeBody, Decoded};
use cadmpeg_ir::design::units::UnitSystem;
use cadmpeg_ir::drawings::{Drawing, DrawingDefinition, DrawingSet, SetSheet, Sheet};
use cadmpeg_ir::hash::digest::Sha256Digest;
use cadmpeg_ir::ids::{DrawingId, ProductDefinitionId};
use cadmpeg_ir::products::{ProductDefinition, Storage};
use cadmpeg_ir::report::decode::DecodeTransfer;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::Unstated;
use cadmpeg_ir::unknown::part::GivenUpPart;
use cadmpeg_ir::{CadIr, ExternalDocument, SourceFidelity, SourceMeta};

use crate::container::{
    self, DocumentKind, Spare, CONTENTS, DOCUMENT_DATA, DRAWING_DATA, DRAWING_DOCUMENT, IC_DRAWING,
    SHEETS, VIEWS,
};
use crate::document_properties::{self, DOCUMENT_SUMMARY_INFORMATION, SUMMARY_INFORMATION};
use crate::frame;
use crate::loss::IronCadLossCode;
use crate::preview::{self, PREVIEW};
use crate::shared_objects::{self, SHARED_OBJECTS};
use crate::{dialect, units};

const SHEET_NAME_LIMIT: usize = 128;
const VIEW_NAME_LIMIT: usize = 256;
const REFERENCED_SCENE_LIMIT: usize = 128;
const SCAN_STREAM_BYTE_LIMIT: u64 = 4 * 1024 * 1024;
const NAMED_LIST_LIMIT: usize = 16;

const STANDARD_VIEW_LABELS: [&str; 12] = [
    "Front View",
    "Top View",
    "Right View",
    "Left View",
    "Back View",
    "Bottom View",
    "Isometric View",
    "Section View",
    "Detail View",
    "Auxiliary View",
    "Projected View",
    "Broken View",
];

#[derive(Debug, Default)]
struct DrawingScan {
    sheets: Vec<String>,
    views: Vec<String>,
    referenced_scenes: Vec<String>,
    scanned_streams: BTreeSet<String>,
}

impl DrawingScan {
    fn push_sheet(&mut self, name: &str) {
        push_unique(&mut self.sheets, name, SHEET_NAME_LIMIT);
    }

    fn push_view(&mut self, name: &str) {
        push_unique(&mut self.views, name, VIEW_NAME_LIMIT);
    }

    fn push_scene(&mut self, path: &str) {
        push_unique(&mut self.referenced_scenes, path, REFERENCED_SCENE_LIMIT);
    }
}

fn push_unique(list: &mut Vec<String>, raw: &str, limit: usize) {
    if list.len() >= limit {
        return;
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return;
    }
    let (cleaned, _) = attribute_text_checked(trimmed);
    let Some(cleaned) = cleaned else {
        return;
    };
    if !list
        .iter()
        .any(|existing| existing.eq_ignore_ascii_case(&cleaned))
    {
        list.push(cleaned);
    }
}

pub(crate) fn decode(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
    snapshot: &CompoundSnapshot<'_>,
) -> Result<Decoded, CodecError> {
    let digest = Sha256Digest::digest(root.window());
    let mut ir = CadIr::empty();
    ir.source = Some(SourceMeta::classified(
        dialect::drawing_layers(),
        BTreeMap::new(),
    ));
    let mut streams = StreamLedger::default();
    let mut losses = Vec::new();
    let mut spare = Spare::default();

    if ctx.container_only() {
        let (mut container_losses, stream_parts) = container::reports(streams, ctx, snapshot)?;
        let mut source_fidelity = SourceFidelity::new(digest);
        GivenUpPart::commit_all(
            stream_parts,
            ctx,
            &mut ir,
            &mut source_fidelity,
            &mut container_losses,
        )?;
        let mut body = DecodeBody::new(DecodeTransfer::at(ctx.depth(), false));
        body.losses = container_losses;
        return Ok(Decoded {
            ir,
            body,
            source_fidelity,
        });
    }

    let mut scan = DrawingScan::default();
    collect_directory_metadata(snapshot, &mut scan);

    let document = container::read(&mut streams, ctx, snapshot, DOCUMENT_DATA, Ok)?;
    let doc_units = document
        .as_ref()
        .and_then(|stream| drawing_units(stream.window(), &mut losses));
    if let Some(doc_stream) = document {
        let before = (
            scan.sheets.len(),
            scan.views.len(),
            scan.referenced_scenes.len(),
        );
        scan_payload(doc_stream.window(), &mut scan);
        if (
            scan.sheets.len(),
            scan.views.len(),
            scan.referenced_scenes.len(),
        ) != before
        {
            scan.scanned_streams.insert(DOCUMENT_DATA.to_owned());
        }
    }

    document_properties::project_drawing(ctx, snapshot, &mut ir, &mut spare)?;
    preview::project_for(ctx, snapshot, DocumentKind::Drawing, &mut ir, &mut spare)?;
    shared_objects::project_for(ctx, snapshot, DocumentKind::Drawing, &mut ir, &mut spare)?;

    scan_drawing_streams(ctx, snapshot, &mut scan)?;

    if let Some(source) = ir.source.as_ref() {
        if let Some(scene_prop) = source
            .attributes
            .get(&cadmpeg_core::nonblank_literal!("referenced_scene"))
        {
            scan.push_scene(scene_prop);
        }
        if scan.sheets.is_empty() {
            if let Some(count) = source
                .attributes
                .get(&cadmpeg_core::nonblank_literal!("sheet_count"))
                .and_then(|raw| raw.trim().parse::<usize>().ok())
            {
                for idx in 1..=count.min(SHEET_NAME_LIMIT) {
                    scan.push_sheet(&format!("Sheet{idx}"));
                }
            }
        }
    }

    emit_source_attributes(ctx, &mut ir, &scan);
    emit_drawings(ctx, &mut ir, &scan.sheets)?;
    emit_products(ctx, &mut ir, &scan.referenced_scenes, doc_units)?;
    emit_drawing_losses(snapshot, &scan, &mut losses);

    let (mut container_losses, stream_parts) = container::reports(streams, ctx, snapshot)?;
    container_losses.append(&mut losses);
    container_losses.append(&mut spare.losses);
    let mut all_given_up = stream_parts;
    all_given_up.append(&mut spare.given_up);

    let mut source_fidelity = SourceFidelity::new(digest);
    GivenUpPart::commit_all(
        all_given_up,
        ctx,
        &mut ir,
        &mut source_fidelity,
        &mut container_losses,
    )?;
    ir.finalize();

    let mut body = DecodeBody::new(DecodeTransfer::at(ctx.depth(), false));
    body.losses = container_losses;
    Ok(Decoded {
        ir,
        body,
        source_fidelity,
    })
}

fn drawing_units(payload: &[u8], losses: &mut Vec<LossNote>) -> Option<UnitSystem> {
    let parsed = units::scene_units(payload)?;
    for note in parsed.unrecognized {
        losses.push(IronCadLossCode::UnitsUnrecognized.note(format!("`{DOCUMENT_DATA}`: {note}")));
    }
    for note in parsed.conflicts {
        losses.push(IronCadLossCode::UnitsScaleConflict.note(format!("`{DOCUMENT_DATA}`: {note}")));
    }
    parsed.units
}

fn collect_directory_metadata(snapshot: &CompoundSnapshot<'_>, scan: &mut DrawingScan) {
    for entry in snapshot.entries() {
        let path = entry.path();
        if let Some(child) = container::direct_child_after(path, SHEETS) {
            scan.push_sheet(child);
        }
        if let Some(child) = container::direct_child_after(path, VIEWS) {
            scan.push_view(child);
        }
    }
}

fn is_drawing_metadata_stream(path: &str) -> bool {
    [
        CONTENTS,
        IC_DRAWING,
        DRAWING_DOCUMENT,
        DRAWING_DATA,
        SHEETS,
        VIEWS,
    ]
    .iter()
    .any(|name| {
        path.eq_ignore_ascii_case(name)
            || path
                .get(..name.len())
                .is_some_and(|head| head.eq_ignore_ascii_case(name))
                && path.as_bytes().get(name.len()) == Some(&b'/')
    })
}

fn scan_drawing_streams(
    ctx: &DecodeContext<'_>,
    snapshot: &CompoundSnapshot<'_>,
    scan: &mut DrawingScan,
) -> Result<(), CodecError> {
    for entry in snapshot.entries() {
        let CompoundEntry::Stream(stream) = entry else {
            continue;
        };
        let path = stream.path();
        if !is_drawing_metadata_stream(path)
            || stream.logical_size() == 0
            || stream.logical_size() > SCAN_STREAM_BYTE_LIMIT
            || stream.chain_error().is_some()
        {
            continue;
        }
        let Ok(opened) = ctx.run_part(|| snapshot.open_part(ctx, stream))? else {
            continue;
        };
        let payload = if frame::is_framed(opened.window()) {
            match container::unframed(ctx, opened)? {
                Ok(decoded) => decoded.payload,
                Err(_) => opened,
            }
        } else {
            opened
        };
        let before = (
            scan.sheets.len(),
            scan.views.len(),
            scan.referenced_scenes.len(),
        );
        scan_payload(payload.window(), scan);
        if (
            scan.sheets.len(),
            scan.views.len(),
            scan.referenced_scenes.len(),
        ) != before
        {
            scan.scanned_streams.insert(path.to_owned());
        }
    }
    Ok(())
}

fn scan_payload(bytes: &[u8], scan: &mut DrawingScan) {
    let mut strings = Vec::new();
    collect_ascii_runs(bytes, &mut strings);
    collect_utf16le_runs(bytes, &mut strings);
    for text in strings {
        extract_ics_references(&text, scan);
        extract_sheet_and_view_tokens(&text, scan);
    }
}

fn collect_ascii_runs(bytes: &[u8], out: &mut Vec<String>) {
    let mut start = None;
    for (idx, &b) in bytes.iter().enumerate() {
        if (0x20..=0x7e).contains(&b) {
            if start.is_none() {
                start = Some(idx);
            }
        } else if let Some(begin) = start.take() {
            if idx.checked_sub(begin).is_some_and(|len| len >= 4) {
                if let Some(slice) = bytes.get(begin..idx) {
                    if let Ok(text) = std::str::from_utf8(slice) {
                        out.push(text.to_owned());
                    }
                }
            }
        }
    }
    if let Some(begin) = start {
        if bytes.len().checked_sub(begin).is_some_and(|len| len >= 4) {
            if let Some(slice) = bytes.get(begin..) {
                if let Ok(text) = std::str::from_utf8(slice) {
                    out.push(text.to_owned());
                }
            }
        }
    }
}

fn collect_utf16le_runs(bytes: &[u8], out: &mut Vec<String>) {
    for phase in 0..2 {
        let mut current = String::new();
        let mut at = phase;
        while let Some(unit) = View::u16_le_at(bytes, at) {
            let Some(next) = at.checked_add(2) else {
                break;
            };
            at = next;
            if (0x0020..=0x007e).contains(&unit) {
                if let Some(ch) = char::from_u32(u32::from(unit)) {
                    current.push(ch);
                }
            } else if current.len() >= 4 {
                out.push(std::mem::take(&mut current));
            } else {
                current.clear();
            }
        }
        if current.len() >= 4 {
            out.push(current);
        }
    }
}

fn extract_ics_references(text: &str, scan: &mut DrawingScan) {
    let lower = text.to_ascii_lowercase();
    let mut search = 0_usize;
    while let Some(pos) = lower.get(search..).and_then(|tail| tail.find(".ics")) {
        let Some(ext_start) = search.checked_add(pos) else {
            break;
        };
        let Some(ext_end) = ext_start.checked_add(4) else {
            break;
        };
        let boundary_ok = text
            .as_bytes()
            .get(ext_end)
            .is_none_or(|b| !b.is_ascii_alphanumeric() && *b != b'_' && *b != b'-');
        if boundary_ok {
            if let Some(prefix) = text.get(..ext_start) {
                let start = prefix
                    .rfind(|ch: char| {
                        matches!(
                            ch,
                            '"' | '\'' | '<' | '>' | '|' | ';' | ',' | '?' | '*' | '\t'
                        )
                    })
                    .map_or(0, |idx| idx.checked_add(1).unwrap_or(prefix.len()));
                if let Some(candidate) = text.get(start..ext_end) {
                    let candidate = trim_leading_label(candidate.trim());
                    if is_plausible_ics_path(candidate) {
                        scan.push_scene(candidate);
                    }
                }
            }
        }
        search = ext_end;
    }
}

fn trim_leading_label(candidate: &str) -> &str {
    // Preserve Windows drive prefixes like `C:\...` while stripping key=value prefixes.
    if let Some((before, after)) = candidate.rsplit_once('=') {
        if !before.is_empty() && !after.trim().is_empty() {
            return after.trim();
        }
    }
    candidate
}

fn is_plausible_ics_path(candidate: &str) -> bool {
    if candidate.len() <= 4 || candidate.len() > 512 {
        return false;
    }
    let Some(stem_end) = candidate.len().checked_sub(4) else {
        return false;
    };
    let Some(stem) = candidate.get(..stem_end) else {
        return false;
    };
    let last_segment = path_basename(stem);
    !last_segment.is_empty() && last_segment.bytes().any(|b| b.is_ascii_alphanumeric())
}

fn extract_sheet_and_view_tokens(text: &str, scan: &mut DrawingScan) {
    let trimmed = text.trim();
    if is_named_sheet(trimmed) {
        scan.push_sheet(trimmed);
    }
    if is_named_view(trimmed) {
        scan.push_view(trimmed);
    }
    for token in trimmed.split_ascii_whitespace() {
        if is_named_sheet(token) {
            scan.push_sheet(token);
        }
        if is_named_view(token) {
            scan.push_view(token);
        }
    }
    for label in STANDARD_VIEW_LABELS {
        if contains_ascii_case_insensitive(trimmed, label) {
            scan.push_view(label);
        }
    }
}

fn is_named_sheet(text: &str) -> bool {
    let Some(rest) = strip_ascii_prefix(text, "Sheet") else {
        return false;
    };
    let rest = rest.trim_start_matches([' ', '_', '-']);
    !rest.is_empty() && rest.len() <= 32 && rest.bytes().all(|b| b.is_ascii_digit())
}

fn is_named_view(text: &str) -> bool {
    let Some(rest) = strip_ascii_prefix(text, "View") else {
        return false;
    };
    let rest = rest.trim_start_matches([' ', '_', '-']);
    !rest.is_empty() && rest.len() <= 32 && rest.bytes().all(|b| b.is_ascii_digit())
}

fn strip_ascii_prefix<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    let head = text.get(..prefix.len())?;
    head.eq_ignore_ascii_case(prefix)
        .then(|| text.get(prefix.len()..))
        .flatten()
}

fn contains_ascii_case_insensitive(haystack: &str, needle: &str) -> bool {
    haystack
        .to_ascii_lowercase()
        .contains(&needle.to_ascii_lowercase())
}

fn emit_source_attributes(ctx: &DecodeContext<'_>, ir: &mut CadIr, scan: &DrawingScan) {
    let Some(source) = ir.source.as_mut() else {
        return;
    };
    let mut insert = |key: NonBlankString, value: String| {
        let Some(total) = key.as_str().len().checked_add(value.len()) else {
            return;
        };
        let bytes = u64_from_index(total);
        if ctx
            .admit_optional(bytes, 0, "admit IronCAD drawing metadata attribute")
            .is_ok()
        {
            source.attributes.insert(key, value);
        }
    };
    insert(
        cadmpeg_core::nonblank_literal!("document_kind"),
        "drawing".to_owned(),
    );
    if !scan.sheets.is_empty() {
        insert(
            cadmpeg_core::nonblank_literal!("drawing_sheet_count"),
            scan.sheets.len().to_string(),
        );
        insert(
            cadmpeg_core::nonblank_literal!("drawing_sheet_names"),
            scan.sheets.join(", "),
        );
    }
    if !scan.views.is_empty() {
        insert(
            cadmpeg_core::nonblank_literal!("drawing_view_count"),
            scan.views.len().to_string(),
        );
        insert(
            cadmpeg_core::nonblank_literal!("drawing_view_names"),
            scan.views.join(", "),
        );
    }
    if !scan.referenced_scenes.is_empty() {
        insert(
            cadmpeg_core::nonblank_literal!("drawing_referenced_scene_count"),
            scan.referenced_scenes.len().to_string(),
        );
        insert(
            cadmpeg_core::nonblank_literal!("drawing_referenced_scenes"),
            scan.referenced_scenes.join(", "),
        );
    }
}

fn drawing_id(kind: &str, index: usize) -> DrawingId {
    let namespace = match kind {
        "set" => cadmpeg_ir::identity_namespace!("ironcad", "drawing", "set"),
        _ => cadmpeg_ir::identity_namespace!("ironcad", "drawing", "sheet"),
    };
    DrawingId::compose(&namespace, u64_from_index(index))
}

fn scene_definition_id(index: usize) -> ProductDefinitionId {
    ProductDefinitionId::compose(
        &cadmpeg_ir::identity_namespace!("ironcad", "drawing", "referenced-scene"),
        u64_from_index(index),
    )
}

fn emit_drawings(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    sheets: &[String],
) -> Result<(), CodecError> {
    if sheets.is_empty() {
        return Ok(());
    }
    let mut sheet_refs = Vec::new();
    for (idx, name) in sheets.iter().enumerate() {
        ctx.charge_entities(1, "admit IronCAD drawing sheet")?;
        let id = drawing_id("sheet", idx);
        let mut drawing = Drawing::new(id.clone(), DrawingDefinition::Sheet(Sheet::new()));
        drawing.name = Some(name.clone());
        drawing.unstated = Some(Unstated::Members);
        ir.model.drawings.push(drawing);
        let number = idx
            .checked_add(1)
            .ok_or_else(|| CodecError::Malformed("drawing sheet index overflow".to_owned()))?;
        sheet_refs.push(SetSheet {
            number: NonBlankString::new(number.to_string()),
            ..SetSheet::new(id)
        });
    }
    ctx.charge_entities(1, "admit IronCAD drawing set")?;
    let set_id = drawing_id("set", 0);
    ir.model.drawings.push(Drawing::new(
        set_id,
        DrawingDefinition::Set(DrawingSet {
            drawing_type: Some(cadmpeg_core::nonblank_literal!("drawing")),
            sheets: sheet_refs,
            ..DrawingSet::new()
        }),
    ));
    Ok(())
}

fn emit_products(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    referenced_scenes: &[String],
    doc_units: Option<UnitSystem>,
) -> Result<(), CodecError> {
    for (idx, path) in referenced_scenes.iter().enumerate() {
        ctx.charge_entities(1, "admit IronCAD drawing referenced scene")?;
        let mut definition = ProductDefinition::new(
            scene_definition_id(idx),
            Storage::External(ExternalDocument::path(path)),
        );
        let basename = path_basename(path);
        if !basename.is_empty() {
            definition.source_name = Some(basename.to_owned());
        }
        definition.unstated = Some(Unstated::Members);
        ir.model.product_definitions.push(definition);
    }

    let title = source_attribute(ir, &cadmpeg_core::nonblank_literal!("title"));
    let description = source_attribute(ir, &cadmpeg_core::nonblank_literal!("subject"))
        .or_else(|| source_attribute(ir, &cadmpeg_core::nonblank_literal!("comments")));
    let source_name = source_attribute(ir, &cadmpeg_core::nonblank_literal!("file_name"));

    if let Some(root) = ir.state_root_definition(
        ctx,
        ProductDefinitionId::compose(
            &cadmpeg_ir::identity_namespace!("ironcad", "drawing", "product-definition"),
            cadmpeg_ir::identity_key!("root"),
        ),
        ExternalDocument::default(),
    )? {
        root.units = doc_units;
        root.title = title;
        root.description = description;
        root.source_name = source_name;
    }
    Ok(())
}

fn source_attribute(ir: &CadIr, key: &NonBlankString) -> Option<String> {
    ir.source
        .as_ref()
        .and_then(|source| source.attributes.get(key))
        .cloned()
}

fn emit_drawing_losses(
    snapshot: &CompoundSnapshot<'_>,
    scan: &DrawingScan,
    losses: &mut Vec<LossNote>,
) {
    if scan.sheets.is_empty() {
        losses.push(IronCadLossCode::DrawingSheetsNotTransferred.note(
            "IronCAD 2D drawing sheet definitions, borders, title blocks, and 2D sheet geometry \
             are not transferred",
        ));
    } else {
        losses.push(IronCadLossCode::DrawingSheetsNotTransferred.note(format!(
            "IronCAD 2D drawing declares {} sheet(s) ({}); sheet borders, title blocks, and 2D \
             sheet geometry are not transferred",
            scan.sheets.len(),
            format_named_list(&scan.sheets)
        )));
    }

    if scan.views.is_empty() {
        losses.push(
            IronCadLossCode::DrawingViewsNotTransferred
                .note("IronCAD 2D drawing views and projected 2D geometry are not transferred"),
        );
    } else {
        losses.push(IronCadLossCode::DrawingViewsNotTransferred.note(format!(
            "IronCAD 2D drawing declares {} view(s) ({}); projected 2D view geometry and view \
             placements are not transferred",
            scan.views.len(),
            format_named_list(&scan.views)
        )));
    }

    losses.push(
        IronCadLossCode::DrawingDimensionsNotTransferred
            .note("IronCAD 2D drawing dimensions and geometric tolerances are not transferred"),
    );
    losses.push(IronCadLossCode::DrawingAnnotationsNotTransferred.note(
        "IronCAD 2D drawing annotations, notes, callouts, symbols, and tables are not transferred",
    ));

    if !scan.referenced_scenes.is_empty() {
        losses.push(
            IronCadLossCode::DrawingReferencedScenesExternal.note(format!(
                "{} referenced IronCAD scene file(s) are external and not decoded: {}",
                scan.referenced_scenes.len(),
                format_named_list(&scan.referenced_scenes)
            )),
        );
    }

    for entry in snapshot.entries() {
        let CompoundEntry::Stream(stream) = entry else {
            continue;
        };
        let path = stream.path();
        let handled = [
            SUMMARY_INFORMATION,
            DOCUMENT_SUMMARY_INFORMATION,
            PREVIEW,
            SHARED_OBJECTS,
            DOCUMENT_DATA,
        ]
        .iter()
        .any(|name| path.eq_ignore_ascii_case(name));
        if handled || stream.logical_size() == 0 || stream.chain_error().is_some() {
            continue;
        }
        let state = if scan.scanned_streams.contains(path) {
            "is decoded in part"
        } else {
            "is not decoded"
        };
        losses.push(container::drawing_pending(stream, format_args!("{state}")));
    }
}

fn path_basename(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

fn format_named_list(items: &[String]) -> String {
    if let Some(more) = items.len().checked_sub(NAMED_LIST_LIMIT).filter(|&n| n > 0) {
        format!(
            "{}, ... (+{more} more)",
            items.get(..NAMED_LIST_LIMIT).unwrap_or(items).join(", ")
        )
    } else {
        items.join(", ")
    }
}

#[cfg(test)]
mod tests;
