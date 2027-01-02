// SPDX-License-Identifier: Apache-2.0
//! Container-summary entries and notes for the parts of a PDF document that do
//! not depend on the 3D model format.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::collections::BTreeMap;

use cadmpeg_core::container::{ContainerEntry, ContainerRole, EntryStorage, VerbatimLabel};
use cadmpeg_core::decode::u64_from_index;

use crate::model3d::{
    OtherPdfStream, Pdf3dAnnotation, PdfAttachment, PdfCalloutAnnotation, PdfExtraction,
};
use crate::object::PdfObjId;
use crate::views::Pdf3dView;

impl PdfExtraction<'_> {
    /// Inventory of unsupported 3D payloads, 3D annotations, views, callouts,
    /// and file attachments.
    pub fn container_entries(&self) -> Vec<ContainerEntry> {
        let unsupported = self
            .unsupported_streams
            .iter()
            .enumerate()
            .map(|(idx, other)| unsupported_entry(idx, other));
        let annotations = self
            .annotations
            .iter()
            .enumerate()
            .map(|(idx, annot)| annotation_entry(idx, annot));
        let views = self
            .views
            .iter()
            .enumerate()
            .map(|(idx, view)| view_entry(idx, view));
        let callouts = self
            .callouts
            .iter()
            .enumerate()
            .map(|(idx, callout)| callout_entry(idx, callout));
        let attachments = self
            .attachments
            .iter()
            .enumerate()
            .map(|(idx, file)| attachment_entry(idx, file));
        unsupported
            .chain(annotations)
            .chain(views)
            .chain(callouts)
            .chain(attachments)
            .collect()
    }

    /// One message for each file that the document attaches, with its name and
    /// kind. The content of an attachment is not decoded.
    pub fn attachment_notes(&self) -> impl Iterator<Item = String> + '_ {
        self.attachments.iter().map(|file| {
            let kind = match (&file.mime_type, file.is_cad_companion) {
                (Some(mime), true) => format!("CAD file, {mime}"),
                (None, true) => "CAD file".to_owned(),
                (Some(mime), false) => mime.clone(),
                (None, false) => "file".to_owned(),
            };
            format!("PDF attachment `{}` ({kind}) is not decoded", file.name)
        })
    }

    /// Message for the review graphics that carry no model semantics, or `None`
    /// when the document has no callout, measurement, or 3D comment.
    pub fn graphic_annotation_note(&self) -> Option<String> {
        let measurements = self
            .views
            .iter()
            .flat_map(|view| &view.measurements)
            .count();
        let comments = self.views.iter().flat_map(|view| &view.comments).count();
        let mut parts = Vec::new();
        if !self.callouts.is_empty() {
            parts.push(format!(
                "{} graphic-only callout annotation(s)",
                self.callouts.len()
            ));
        }
        if measurements > 0 {
            parts.push(format!("{measurements} 3D measurement(s)"));
        }
        if comments > 0 {
            parts.push(format!("{comments} 3D comment(s)"));
        }
        (!parts.is_empty()).then(|| {
            format!(
                "3D PDF carries {}; no semantic PMI requirement is inferred",
                parts.join(", ")
            )
        })
    }
}

fn reference((object, generation): PdfObjId) -> String {
    format!("{object} {generation} R")
}

fn references<'a>(ids: impl Iterator<Item = &'a Option<PdfObjId>>) -> String {
    ids.flatten()
        .map(|(object, generation)| format!("{object} {generation}"))
        .collect::<Vec<_>>()
        .join(",")
}

fn metadata_entry(name: String, attributes: BTreeMap<String, String>) -> ContainerEntry {
    ContainerEntry {
        name,
        role: ContainerRole::Metadata,
        storage: EntryStorage::verbatim(VerbatimLabel::None, 0),
        attributes,
    }
}

fn unsupported_entry(idx: usize, other: &OtherPdfStream) -> ContainerEntry {
    let name = match other.object_id {
        Some((obj, generation)) => {
            format!("pdf-unsupported-stream[{idx}] (obj {obj} {generation})")
        }
        None => format!("pdf-unsupported-stream[{idx}]"),
    };
    let attributes = BTreeMap::from([
        ("subtype".to_owned(), other.subtype.clone()),
        ("filter".to_owned(), other.filter.clone()),
    ]);
    ContainerEntry {
        name,
        role: ContainerRole::Auxiliary,
        storage: EntryStorage::verbatim(VerbatimLabel::None, u64_from_index(other.stored_len)),
        attributes,
    }
}

fn annotation_entry(idx: usize, annot: &Pdf3dAnnotation) -> ContainerEntry {
    let mut attrs = BTreeMap::new();
    if let Some(label) = &annot.name {
        attrs.insert("name".to_owned(), label.clone());
    }
    if let Some(id) = annot.stream_ref {
        attrs.insert("stream_ref".to_owned(), reference(id));
    }
    attrs.insert(
        "stream_status".to_owned(),
        annot.stream_status.label().to_owned(),
    );
    if let Some(id) = annot.default_view_ref {
        attrs.insert("default_view_ref".to_owned(), reference(id));
        attrs.insert(
            "default_view_resolved".to_owned(),
            annot.default_view_resolved.to_string(),
        );
    }
    attrs.insert(
        "view_array_count".to_owned(),
        annot.view_array_refs.len().to_string(),
    );
    if !annot.unresolved_view_refs.is_empty() {
        attrs.insert(
            "unresolved_view_count".to_owned(),
            annot.unresolved_view_refs.len().to_string(),
        );
    }
    if let Some(act) = &annot.activation {
        if let Some(trigger) = &act.trigger {
            attrs.insert("activation".to_owned(), trigger.clone());
        }
        if let Some(deactivate) = &act.deactivate {
            attrs.insert("deactivation".to_owned(), deactivate.clone());
        }
        if let Some(toolbar) = act.toolbar {
            attrs.insert("toolbar".to_owned(), toolbar.to_string());
        }
        if let Some(panel) = act.navigation_panel {
            attrs.insert("navigation_panel".to_owned(), panel.to_string());
        }
    }
    metadata_entry(
        format!(
            "pdf-3d-annotation[{idx}] (obj {} {})",
            annot.object_id.0, annot.object_id.1
        ),
        attrs,
    )
}

fn view_entry(idx: usize, view: &Pdf3dView) -> ContainerEntry {
    let mut attrs = BTreeMap::new();
    if let Some(label) = view.display_name() {
        attrs.insert("name".to_owned(), label.to_owned());
    }
    if let Some(path) = &view.u3d_path {
        attrs.insert("u3d_path".to_owned(), path.clone());
    }
    attrs.insert("default".to_owned(), view.is_default.to_string());
    attrs.insert("node_count".to_owned(), view.nodes.len().to_string());
    if view.nodes.iter().any(|node| node.object_id.is_some()) {
        attrs.insert(
            "node_objects".to_owned(),
            references(view.nodes.iter().map(|node| &node.object_id)),
        );
    }
    if view.nodes.iter().any(|node| node.opacity.is_some()) {
        attrs.insert("has_node_opacity".to_owned(), "true".to_owned());
    }
    if view.nodes.iter().any(|node| node.matrix.is_some()) {
        attrs.insert("has_node_matrix".to_owned(), "true".to_owned());
    }
    let sections = &view.cross_sections;
    attrs.insert("cross_section_count".to_owned(), sections.len().to_string());
    if sections.iter().any(|section| section.object_id.is_some()) {
        attrs.insert(
            "cross_section_objects".to_owned(),
            references(sections.iter().map(|section| &section.object_id)),
        );
    }
    if sections.iter().any(|s| s.plane_opacity.is_some()) {
        attrs.insert("has_section_opacity".to_owned(), "true".to_owned());
    }
    if sections.iter().any(|s| s.intersection_visible.is_some()) {
        attrs.insert("has_intersection_visible".to_owned(), "true".to_owned());
    }
    if !view.unresolved_node_refs.is_empty() {
        attrs.insert(
            "unresolved_node_count".to_owned(),
            view.unresolved_node_refs.len().to_string(),
        );
    }
    if !view.unresolved_section_refs.is_empty() {
        attrs.insert(
            "unresolved_section_count".to_owned(),
            view.unresolved_section_refs.len().to_string(),
        );
    }
    metadata_entry(
        format!(
            "pdf-3d-view[{idx}] (obj {} {})",
            view.object_id.0, view.object_id.1
        ),
        attrs,
    )
}

fn callout_entry(idx: usize, callout: &PdfCalloutAnnotation) -> ContainerEntry {
    let mut attrs = BTreeMap::from([
        ("subtype".to_owned(), callout.subtype.clone()),
        ("kind".to_owned(), "graphic-only".to_owned()),
    ]);
    if let Some(label) = &callout.name {
        attrs.insert("name".to_owned(), label.clone());
    }
    if let Some(id) = callout.view_ref {
        attrs.insert("view_ref".to_owned(), reference(id));
        attrs.insert(
            "view_resolved".to_owned(),
            callout.view_resolved.to_string(),
        );
    }
    if let Some(id) = callout.node_ref {
        attrs.insert("node_ref".to_owned(), reference(id));
        attrs.insert(
            "node_resolved".to_owned(),
            callout.node_resolved.to_string(),
        );
    }
    if let Some(node_name) = &callout.node_name {
        attrs.insert("node_name".to_owned(), node_name.clone());
    }
    metadata_entry(
        format!(
            "pdf-callout[{idx}] (obj {} {})",
            callout.object_id.0, callout.object_id.1
        ),
        attrs,
    )
}

fn attachment_entry(idx: usize, file: &PdfAttachment) -> ContainerEntry {
    let mut attrs = BTreeMap::from([(
        "cad_companion".to_owned(),
        file.is_cad_companion.to_string(),
    )]);
    if let Some(mime) = &file.mime_type {
        attrs.insert("mime_type".to_owned(), mime.clone());
    }
    ContainerEntry {
        name: format!("pdf-attachment[{idx}] {}", file.name),
        role: ContainerRole::Auxiliary,
        storage: EntryStorage::verbatim(VerbatimLabel::None, file.size.unwrap_or(0)),
        attributes: attrs,
    }
}
