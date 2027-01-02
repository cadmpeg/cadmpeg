// SPDX-License-Identifier: Apache-2.0
//! Design decode.
//!
//! Decode opens the file, classifies it, reads the document header into the
//! source metadata, and checks every blob reference. The final state of a
//! container's model cache decodes into neutral topology. Each container member,
//! or the whole plain JSON document, is retained as an unknown record of the
//! `solidcraft` native namespace, so every byte survives; each family of
//! content that is retained without decoding is named by a loss.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{u64_from_index, ArenaClass, DecodeContext, DecodeDepth, View};
use cadmpeg_core::dialect::DialectLayers;
use cadmpeg_core::text::insert_attribute_text;
use cadmpeg_core::CodecError;
use cadmpeg_ir::annotations::Annotations;
use cadmpeg_ir::codec::{DecodeBody, Decoded};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::hash::digest::Sha256Digest;
use cadmpeg_ir::ids::{IdentityKey, UnknownId};
use cadmpeg_ir::native::unknown::UnknownRecord;
use cadmpeg_ir::report::decode::DecodeTransfer;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::part::{Cause, DecodeParts, GivenUpPart, Part};
use cadmpeg_ir::SourceMeta;
use cadmpeg_ir::{SourceFidelity, StreamName};

use crate::dialect::FORMAT;
use crate::document::Header;
use crate::inspect::JSON_DOCUMENT_ENTRY;
use crate::look::Looks;
use crate::loss::SolidcraftLossCode;
use crate::package::{BlobKind, Marker, MemberRole, Package, DOCUMENT_MEMBER};
use crate::source::Source;

const ATTRIBUTE_DOCUMENT_NAME: &str = "document_name";
const ATTRIBUTE_UNITS: &str = "units";
/// The design format of the document. A writer of another format keeps it,
/// so that the document comes back with the format that its names were
/// saved under.
pub(crate) const ATTRIBUTE_DESIGN_FORMAT: &str = "design_format.solidcraft";
const ATTRIBUTE_FEATURES: &str = "feature_records";
const ATTRIBUTE_PARAMS: &str = "parameter_records";

pub(crate) fn decode<'a>(ctx: &DecodeContext<'a>, root: View<'a>) -> Result<Decoded, CodecError> {
    let source = Source::open(ctx, root)?;
    decode_source(ctx, &source)
}

pub(crate) fn decode_source<'a>(
    ctx: &DecodeContext<'a>,
    source: &Source<'a>,
) -> Result<Decoded, CodecError> {
    let (matched, dialect_loss) = source.classify();
    let audit = source.audit_blobs(ctx)?;
    let mut losses = source.opening_losses();
    losses.extend(dialect_loss);
    losses.extend(audit.losses);
    let version = source.header().and_then(|header| header.tag.version());
    let decodes_model = version.is_some() && !ctx.container_only();
    let decodes_history = version.is_some() && ctx.depth() >= DecodeDepth::Design;
    let mut attributes = BTreeMap::new();
    if let Some(header) = source.header() {
        for (key, text) in [
            (
                cadmpeg_core::nonblank_const!(ATTRIBUTE_DOCUMENT_NAME),
                &header.name,
            ),
            (
                cadmpeg_core::nonblank_const!(ATTRIBUTE_UNITS),
                &header.units,
            ),
        ] {
            let Some(text) = text else {
                continue;
            };
            if insert_attribute_text(&mut attributes, key.clone(), text) {
                losses.push(SolidcraftLossCode::HeaderControlsOmitted.note(format!(
                    "source attribute {key} contained control characters that were omitted"
                )));
            }
        }
        if let Some(version) = version.filter(|_| header.pending.is_empty()) {
            attributes.insert(
                cadmpeg_core::nonblank_const!(ATTRIBUTE_DESIGN_FORMAT),
                version.to_string(),
            );
        }
        attributes.insert(
            cadmpeg_core::nonblank_const!(ATTRIBUTE_FEATURES),
            header.features.to_string(),
        );
        attributes.insert(
            cadmpeg_core::nonblank_const!(ATTRIBUTE_PARAMS),
            header.params.to_string(),
        );
        losses.extend(document_losses(header, decodes_model, decodes_history));
    }
    let mut payload_at = losses.len();
    match &source.package {
        Some(package) => {
            losses.extend(package_losses(package, source.header().is_some()));
            payload_at = losses.len();
        }
        None => losses.push(SolidcraftLossCode::ModelCacheAbsent.note(
            "a plain JSON design carries no model cache: its geometry exists only as the \
             evaluation of its feature history",
        )),
    }
    let mut ir = CadIr::decoded(SourceMeta::classified(
        DialectLayers::of(matched),
        attributes,
    ));
    let mut annotations = Annotations::default();
    let migrated = if decodes_model {
        version
            .zip(source.document.as_ref())
            .and_then(|(v, doc)| crate::migrate::upgrade_tracked(v, &doc.object))
    } else {
        None
    };
    let empty_defaults = crate::migrate::MigratedDefaults::default();
    let migrated_defaults = migrated.as_ref().map_or(&empty_defaults, |m| &m.defaults);
    let active_object = migrated
        .as_ref()
        .map(|m| &m.object)
        .or_else(|| source.document.as_ref().map(|document| &document.object));
    let mut outputs = BTreeMap::new();
    let mut owners = BTreeMap::new();
    let mut final_face_names = BTreeMap::new();
    let mut cached_history = None;
    let mut looks = None;
    let mut unread = Unread::nothing_read();
    let mut given_up = Vec::new();
    if let (Some(package), Some(_)) = (&source.package, source.header()) {
        if !ctx.container_only() && has_cache(package) {
            match ctx.run_part(|| package.member(ctx, DOCUMENT_MEMBER))? {
                Ok(document) => {
                    match ctx.run_part(|| {
                        crate::cache::decode(
                            ctx,
                            package,
                            document,
                            active_object,
                            &migrated_defaults.looks,
                            &mut ir,
                            &mut annotations,
                        )
                    })? {
                        Ok(outcome) => {
                            losses.extend(outcome.losses);
                            unread.cache = outcome.unread;
                            outputs = outcome.outputs;
                            owners = outcome.components;
                            final_face_names = outcome.final_face_names;
                            cached_history = outcome.history;
                            looks = outcome.looks;
                        }
                        Err(error) => {
                            ir.geometry = cadmpeg_ir::brep::Topology::default();
                            ir.model.tessellations.clear();
                            annotations = Annotations::default();
                            given_up.push(ctx.give_up_part(
                                package_part(
                                    package,
                                    "model-cache",
                                    crate::cache::MANIFEST_MEMBER,
                                    UNKNOWN_CONTENT,
                                ),
                                Cause::Unreadable,
                                error,
                            )?);
                        }
                    }
                }
                Err(error) => {
                    given_up.push(ctx.give_up_part(
                        package_part(package, "document-member", DOCUMENT_MEMBER, UNKNOWN_CONTENT),
                        Cause::Unreadable,
                        error,
                    )?);
                }
            }
        }
    }
    if let Some(document) = &source.document {
        if let (Some(_version), true) = (version, decodes_model) {
            let object = active_object.unwrap_or(&document.object);
            let saved_losses = losses.len();
            let history = match ctx.run_part(|| {
                crate::history::decode(
                    ctx,
                    object,
                    migrated_defaults,
                    &outputs,
                    &owners,
                    &mut ir,
                    &mut losses,
                )
            })? {
                Ok(history) => Some(history),
                Err(error) => {
                    ir.design = cadmpeg_ir::document::Design::default();
                    ir.model.product_definitions.clear();
                    ir.model.occurrences.clear();
                    losses.truncate(saved_losses);
                    given_up.push(ctx.give_up_part(
                        document_part(source, "feature-history", [ArenaClass::Design]),
                        Cause::Unreadable,
                        error,
                    )?);
                    None
                }
            };
            if let Some(history) = history {
                annotations.append(history.annotations.build())?;
                let looks = match looks {
                    Some(looks) => looks,
                    None => {
                        let mut look_annotations =
                            cadmpeg_ir::annotations::AnnotationBuilder::new();
                        match ctx.run_part(|| {
                            Looks::without_bodies(
                                ctx,
                                object,
                                &migrated_defaults.looks,
                                &mut ir,
                                &mut look_annotations,
                            )
                        })? {
                            Ok(losses) => {
                                annotations.append(look_annotations.build())?;
                                losses
                            }
                            Err(error) => {
                                unread.sections.insert("appearances", ArenaClass::Model);
                                given_up.push(ctx.give_up_part(
                                    document_part(source, "appearances", [ArenaClass::Model]),
                                    Cause::Unreadable,
                                    error,
                                )?);
                                Vec::new()
                            }
                        }
                    }
                };
                let of_material = SolidcraftLossCode::MaterialDataUndecoded.kind();
                for loss in &looks {
                    let section = if loss.code == of_material {
                        "user_materials"
                    } else {
                        "appearances"
                    };
                    unread.sections.insert(section, ArenaClass::Model);
                }
                losses.extend(looks);
                unread.document = history.unread;
                if decodes_history {
                    crate::cache::name_final_faces(&mut ir, &final_face_names, &history.face_names);
                }
                if let Some(cached) = cached_history.take() {
                    if let Err(error) = ctx.run_part(|| {
                        crate::cache::decode_evaluations(
                            ctx,
                            cached,
                            &history.face_names,
                            &mut ir,
                            &mut annotations,
                            &mut losses,
                            &mut unread.cache,
                        )
                    })? {
                        unread.cache.insert(ArenaClass::Design);
                        let part = match &source.package {
                            Some(package) => package_part(
                                package,
                                "model-cache-history",
                                crate::cache::MANIFEST_MEMBER,
                                [ArenaClass::Design],
                            ),
                            None => {
                                document_part(source, "model-cache-history", [ArenaClass::Design])
                            }
                        };
                        given_up.push(ctx.give_up_part(part, Cause::Unreadable, error)?);
                    }
                }
                if history.unread_joints {
                    unread.sections.insert("assembly", ArenaClass::Design);
                }
                if history.unread_timeline_groups
                    || (!decodes_history && document.object.contains_key("timeline_groups"))
                {
                    unread
                        .sections
                        .insert("timeline_groups", ArenaClass::Design);
                }
                if history.unread_sections.contains("reserved_body_names")
                    || (!decodes_history && document.object.contains_key("reserved_body_names"))
                {
                    unread
                        .sections
                        .insert("reserved_body_names", ArenaClass::Design);
                }
                for name in crate::history::RECORD_SECTIONS {
                    if history.unread_sections.contains(name)
                        || (!decodes_history && document.object.contains_key(*name))
                    {
                        unread.sections.insert(name, ArenaClass::Design);
                    }
                }
                if let Some(counter) = document.object.get("next_component_color_index") {
                    if !counter.is_u64() && !counter.is_null() {
                        unread
                            .sections
                            .insert("next_component_color_index", ArenaClass::Model);
                        losses.push(SolidcraftLossCode::DocumentSectionUndecoded.note(
                            "document section next_component_color_index is not an unsigned integer \
                             counter and stays in the retained section",
                        ));
                    }
                }
                // A section with a record of its own is marked there.
                if !unread_changes(&document.header).is_empty()
                    || document
                        .header
                        .sections
                        .iter()
                        .map(String::as_str)
                        .any(|name| {
                            !DECODED_SECTIONS.contains(&name) && !SECTION_RECORDS.contains(&name)
                        })
                {
                    unread.document.extend(UNKNOWN_CONTENT);
                }
                let package = source.package.as_ref();
                let mut read_section =
                    |name: &'static str,
                     kind: &'static str,
                     read: &mut dyn FnMut(
                        &mut CadIr,
                    )
                        -> Result<crate::section::SectionOutcome, CodecError>|
                     -> Result<(), CodecError> {
                        match ctx.run_part(|| read(&mut ir))? {
                            Ok(section) => {
                                losses.extend(section.losses);
                                unread.read_blobs.extend(section.read_blobs);
                                if section.unread {
                                    unread.sections.insert(name, ArenaClass::Model);
                                }
                            }
                            Err(error) => {
                                unread.sections.insert(name, ArenaClass::Model);
                                given_up.push(ctx.give_up_part(
                                    document_part(source, kind, [ArenaClass::Model]),
                                    Cause::Unreadable,
                                    error,
                                )?);
                            }
                        }
                        Ok(())
                    };
                read_section("canvases", "section-canvases", &mut |ir| {
                    crate::canvas::canvases(ctx, package, &document.object, ir)
                })?;
                read_section("notes", "section-notes", &mut |ir| {
                    crate::notes::notes(ctx, &document.object, ir)
                })?;
                read_section("point_clouds", "section-point-clouds", &mut |ir| {
                    crate::points::clouds(ctx, package, &document.object, ir)
                })?;
                read_section("named_views", "section-named-views", &mut |ir| {
                    crate::views::views(ctx, &document.object, "named_views", ir)
                })?;
                read_section("home_view", "section-home-view", &mut |ir| {
                    crate::views::views(ctx, &document.object, "home_view", ir)
                })?;
                read_section("saved_sections", "section-saved-sections", &mut |ir| {
                    crate::views::views(ctx, &document.object, "saved_sections", ir)
                })?;
            }
        }
    }
    if let Some(cached) = cached_history.take() {
        cached.flush_without_design(&mut losses, &mut unread.cache);
    }
    if let Some(package) = &source.package {
        let mut payloads: BTreeMap<BlobKind, usize> = BTreeMap::new();
        for (name, role) in package.roles() {
            if let MemberRole::Blob(blob) = role {
                if !unread.read_blobs.contains(name) {
                    let entry = payloads.entry(blob.kind).or_default();
                    *entry = entry.checked_add(1).ok_or_else(|| {
                        CodecError::malformed("solidcraft unread payload count overflow")
                    })?;
                }
            }
        }
        if !payloads.is_empty() {
            losses.insert(
                payload_at,
                SolidcraftLossCode::PayloadUndecoded.note(format!(
                    "blob payloads retained without decoding: {}",
                    payloads
                        .iter()
                        .map(|(kind, count)| format!("{count} {}", kind.extension()))
                        .collect::<Vec<_>>()
                        .join(", ")
                )),
            );
        }
    }
    ir.finalize();
    let mut source_fidelity =
        SourceFidelity::with_annotations(annotations, Sha256Digest::digest(source.root.window()));
    if !ctx.container_only() {
        let records = retained_records(ctx, source, decodes_model.then_some(&unread))?;
        source_fidelity.attach_native_unknown_records(&mut ir, FORMAT, records, ctx)?;
        GivenUpPart::commit_all(given_up, ctx, &mut ir, &mut source_fidelity, &mut losses)?;
        if ctx.depth() == DecodeDepth::Design {
            let bytes =
                ctx.retained_copy(source.root.window(), "retain SolidCraft source image")?;
            source_fidelity.retain_unknown_records(
                FORMAT,
                [UnknownRecord::retained(
                    crate::decode::source_image_id(),
                    0,
                    bytes,
                    Vec::new(),
                )],
            )?;
        }
    }
    let mut body = DecodeBody::new(DecodeTransfer::at(
        ctx.depth(),
        ir.has_geometry_besides_display_meshes(),
    ));
    body.losses = losses;
    Ok(Decoded {
        ir,
        body,
        source_fidelity,
    })
}

const DECODED_SECTIONS: &[&str] = &[
    "components",
    "occurrences",
    "assembly",
    "appearances",
    "materials",
    "user_materials",
    "visibility",
    "notes",
    "point_clouds",
    "canvases",
    "timeline_groups",
    "reserved_body_names",
    "next_component_color_index",
    "named_views",
    "home_view",
    "saved_sections",
    "welds",
    "weld_bodies",
    "weld_sequence",
    "cable_routes",
    "configs",
];

const SECTION_RECORDS: &[&str] = &[
    "metadata",
    "plugin_data",
    "render",
    "favorites",
    "browser_groups",
    "timeline_groups",
    "browser_order",
    "configs",
    "plastic",
    "sheet",
    "parts",
    "text_params",
    "param_comments",
    "print_faces",
    "body_components",
    "body_offsets",
    "notes",
    "canvases",
    "point_clouds",
    "links",
    "reserved_body_names",
    "deleted_feature_names",
    "next_component_color_index",
    "appearances",
    "visibility",
    "assembly",
    "named_views",
    "home_view",
    "saved_sections",
    "welds",
    "weld_bodies",
    "weld_sequence",
    "cable_routes",
    "user_materials",
];

/// The pending changes of `header` that this decoder does not read.
fn unread_changes(header: &Header) -> Vec<&str> {
    header
        .pending
        .iter()
        .map(String::as_str)
        .filter(|change| *change != "joint-lateral-offsets")
        .collect()
}

fn document_losses(header: &Header, decodes_model: bool, decodes_history: bool) -> Vec<LossNote> {
    let mut losses = Vec::new();
    let unread = unread_changes(header);
    if !unread.is_empty() {
        losses.push(SolidcraftLossCode::PendingChangeUnread.note(format!(
            "the design lists pending changes this decoder does not read, which stay in the \
             retained document: {}",
            unread.join(", ")
        )));
    }
    if header.params > 0 && !decodes_history {
        losses.push(SolidcraftLossCode::ParametersUndecoded.note(format!(
            "{} parameter records are retained without decoding",
            header.params
        )));
    }
    let undecoded: Vec<&str> = header
        .sections
        .iter()
        .map(String::as_str)
        .filter(|section| {
            if *section == "timeline_groups"
                || *section == "reserved_body_names"
                || crate::history::RECORD_SECTIONS.contains(section)
            {
                !decodes_history
            } else {
                !(decodes_model && DECODED_SECTIONS.contains(section))
            }
        })
        .collect();
    if !undecoded.is_empty() {
        losses.push(SolidcraftLossCode::DocumentSectionUndecoded.note(format!(
            "document sections retained without decoding: {}",
            undecoded.join(", ")
        )));
    }
    losses
}

fn has_cache(package: &Package<'_>) -> bool {
    package.contains(crate::cache::MANIFEST_MEMBER)
        && package.contains(crate::cache::PAYLOAD_MEMBER)
}

fn package_losses(package: &Package<'_>, has_document: bool) -> Vec<LossNote> {
    let mut losses = Vec::new();
    let mut cache = false;
    let mut retained = Vec::new();
    for (name, role) in package.roles() {
        match role {
            MemberRole::Blob(_) => {}
            MemberRole::ModelManifest | MemberRole::ModelBodies => cache = true,
            MemberRole::Preview
            | MemberRole::Thumbnail
            | MemberRole::ThumbnailKey
            | MemberRole::Cache
            | MemberRole::Plugin
            | MemberRole::Provenance
            | MemberRole::Other => retained.push(name.as_str()),
            MemberRole::Marker | MemberRole::Document | MemberRole::Drawing => {}
        }
    }
    if *package.marker() == Marker::Drawing {
        losses.push(
            SolidcraftLossCode::DrawingUndecoded
                .note("the container holds a drawing document, retained without decoding"),
        );
    } else if has_document && !cache {
        losses.push(SolidcraftLossCode::ModelCacheAbsent.note(
            "the container carries no model cache: its geometry exists only as the \
             evaluation of its feature history",
        ));
    }
    if !retained.is_empty() {
        losses.push(SolidcraftLossCode::EntryRetained.note(format!(
            "members retained without decoding: {}",
            retained.join(", ")
        )));
    }
    losses
}

/// The classes content of an unknown kind can hold.
const UNKNOWN_CONTENT: [ArenaClass; 2] = [ArenaClass::Model, ArenaClass::Design];

/// The classes of the content that no neutral record states, for the parts of
/// a design that the decoder reads.
struct Unread {
    /// The design document, without the sections that have a record of their
    /// own.
    document: BTreeSet<ArenaClass>,
    /// The model cache.
    cache: BTreeSet<ArenaClass>,
    /// The decoded sections that hold unread content, with its class.
    sections: BTreeMap<&'static str, ArenaClass>,
    /// The blob members that neutral records state.
    read_blobs: BTreeSet<String>,
}

impl Unread {
    fn nothing_read() -> Self {
        Self {
            document: UNKNOWN_CONTENT.into(),
            cache: UNKNOWN_CONTENT.into(),
            sections: BTreeMap::new(),
            read_blobs: BTreeSet::new(),
        }
    }

    /// The classes that the member `name` with `role` holds undecoded.
    fn of_member(&self, name: &str, role: &MemberRole) -> BTreeSet<ArenaClass> {
        match role {
            MemberRole::Marker | MemberRole::ThumbnailKey => BTreeSet::new(),
            MemberRole::Document => self.document.clone(),
            MemberRole::ModelManifest | MemberRole::ModelBodies => self.cache.clone(),
            MemberRole::Blob(_) if self.read_blobs.contains(name) => BTreeSet::new(),
            MemberRole::Blob(_)
            | MemberRole::Drawing
            | MemberRole::Preview
            | MemberRole::Thumbnail => [ArenaClass::Model].into(),
            MemberRole::Cache | MemberRole::Plugin | MemberRole::Provenance | MemberRole::Other => {
                UNKNOWN_CONTENT.into()
            }
        }
    }

    /// The classes that the record of the document section `name` holds
    /// undecoded.
    fn of_section(&self, name: &str) -> BTreeSet<ArenaClass> {
        if DECODED_SECTIONS.contains(&name) {
            self.sections.get(name).copied().into_iter().collect()
        } else {
            UNKNOWN_CONTENT.into()
        }
    }
}

fn retained_records(
    ctx: &DecodeContext<'_>,
    source: &Source<'_>,
    unread: Option<&Unread>,
) -> Result<Vec<UnknownRecord>, CodecError> {
    let namespace = cadmpeg_ir::identity_namespace!("solidcraft", "native", "entry");
    let mut records = Vec::new();
    let mut retain = |name: &str, bytes: &[u8], untyped: BTreeSet<ArenaClass>| {
        let bytes = ctx.retained_copy(bytes, "retain SolidCraft member")?;
        let id = UnknownId::compose(&namespace, IdentityKey::encode_segment(name));
        records.push(UnknownRecord::retained(id, 0, bytes, Vec::new()).with_untyped(untyped));
        Ok::<_, CodecError>(())
    };
    match &source.package {
        Some(package) => {
            for (name, role) in package.roles() {
                let view = match package.readable_member(ctx, name)? {
                    Some(view) => view,
                    None => package.stored(name)?,
                };
                let untyped = match unread {
                    Some(unread) => unread.of_member(name, role),
                    None if *role == MemberRole::Marker => BTreeSet::new(),
                    None => UNKNOWN_CONTENT.into(),
                };
                retain(name, view.window(), untyped)?;
            }
        }
        None => retain(
            JSON_DOCUMENT_ENTRY,
            source.root.window(),
            unread.map_or_else(|| UNKNOWN_CONTENT.into(), |unread| unread.document.clone()),
        )?,
    }
    if let Some(document) = &source.document {
        let section = cadmpeg_ir::identity_namespace!("solidcraft", "native", "section");
        for name in SECTION_RECORDS {
            let Some(value) = document.object.get(*name) else {
                continue;
            };
            let bytes = serde_json::to_vec(value)
                .map_err(|error| CodecError::malformed(format_args!("design section: {error}")))?;
            ctx.retain_bytes(u64_from_index(bytes.len()), "retain SolidCraft section")?;
            records.push(
                UnknownRecord::retained(
                    UnknownId::compose(&section, IdentityKey::encode_segment(name)),
                    0,
                    bytes,
                    Vec::new(),
                )
                .with_untyped(
                    unread.map_or_else(|| UNKNOWN_CONTENT.into(), |unread| unread.of_section(name)),
                ),
            );
        }
    }
    Ok(records)
}

fn package_part<'a>(
    package: &Package<'a>,
    kind: &'static str,
    name: &str,
    holds: impl IntoIterator<Item = ArenaClass>,
) -> Part<'a> {
    let bytes = match package.stored(name) {
        Ok(view) => view.window(),
        Err(_) => &[],
    };
    let part = Part::at(FORMAT, kind, 0, bytes, holds)
        .named(name)
        .digest_only();
    match StreamName::try_from(name.to_owned()) {
        Ok(stream) => part.in_stream(stream),
        Err(_) => part,
    }
}

fn document_part<'a>(
    source: &Source<'a>,
    kind: &'static str,
    holds: impl IntoIterator<Item = ArenaClass>,
) -> Part<'a> {
    match &source.package {
        Some(package) => package_part(package, kind, DOCUMENT_MEMBER, holds),
        None => Part::new(FORMAT, kind, source.root, holds)
            .named(JSON_DOCUMENT_ENTRY)
            .digest_only(),
    }
}

pub(crate) fn source_image_id() -> UnknownId {
    UnknownId::compose(
        &cadmpeg_ir::identity_namespace!("solidcraft", "native", "source-image"),
        cadmpeg_ir::identity_key!("0"),
    )
}
