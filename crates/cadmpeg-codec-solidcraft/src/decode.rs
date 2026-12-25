// SPDX-License-Identifier: Apache-2.0
//! Design decode.
//!
//! Decode opens the file, classifies it, reads the document header into the
//! source metadata, and checks every blob reference. The final state of a
//! container's model cache decodes into neutral topology. Each container member,
//! or the whole plain JSON document, is retained as an unknown record of the
//! `solidcraft` native namespace, so every byte survives; each family of
//! content that is retained without decoding is named by a loss.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{u64_from_index, ArenaClass, DecodeContext, DecodeDepth, View};
use cadmpeg_core::dialect::DialectLayers;
use cadmpeg_core::text::insert_attribute_text;
use cadmpeg_core::CodecError;
use cadmpeg_ir::annotations::Annotations;
use cadmpeg_ir::codec::{DecodeBody, Decoded};
use cadmpeg_ir::document::{CadIr, SourceMeta};
use cadmpeg_ir::hash::digest::Sha256Digest;
use cadmpeg_ir::ids::{IdentityKey, UnknownId};
use cadmpeg_ir::report::decode::DecodeTransfer;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::UnknownRecord;
use cadmpeg_ir::SourceFidelity;

use crate::dialect::FORMAT;
use crate::document::Header;
use crate::inspect::JSON_DOCUMENT_ENTRY;
use crate::loss::SolidcraftLossCode;
use crate::package::{BlobKind, Marker, MemberRole, Package, DOCUMENT_MEMBER};
use crate::source::Source;

/// Source attribute: the document name.
const ATTRIBUTE_DOCUMENT_NAME: &str = "document_name";
/// Source attribute: the document length unit.
const ATTRIBUTE_UNITS: &str = "units";
/// Source attribute: the feature record count.
const ATTRIBUTE_FEATURES: &str = "feature_records";
/// Source attribute: the parameter record count.
const ATTRIBUTE_PARAMS: &str = "parameter_records";

pub(crate) fn decode<'a>(ctx: &DecodeContext<'a>, root: View<'a>) -> Result<Decoded, CodecError> {
    let source = Source::open(ctx, root)?;
    let (matched, dialect_loss) = source.classify();
    let audit = source.audit_blobs(ctx)?;
    let mut losses = source.opening_losses();
    losses.extend(dialect_loss);
    losses.extend(audit.losses);
    // An earlier format is upgraded to the current one before its history
    // decodes; a document whose format tag is not a design format keeps its
    // history retained.
    let version = source.header().and_then(|header| header.tag.version());
    // The model (product structure, notes, assets) decodes at geometry depth;
    // the history needs design depth.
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
    match &source.package {
        Some(package) => losses.extend(package_losses(package, source.header().is_some())),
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
    let mut geometry_transferred = false;
    let mut outputs = BTreeMap::new();
    let mut owners = BTreeMap::new();
    let mut unread = Unread::nothing_read();
    if let (Some(package), Some(_)) = (&source.package, source.header()) {
        if !ctx.container_only() && has_cache(package) {
            let document = package.member(ctx, DOCUMENT_MEMBER)?;
            let object = source.document.as_ref().map(|document| &document.object);
            let outcome =
                crate::cache::decode(ctx, package, document, object, &mut ir, &mut annotations)?;
            geometry_transferred = outcome.bodies > 0;
            losses.extend(outcome.losses);
            unread.cache = outcome.unread;
            outputs = outcome.outputs;
            owners = outcome.components;
        }
    }
    if let Some(document) = &source.document {
        if let (Some(version), true) = (version, decodes_model) {
            let history = crate::history::decode(
                ctx,
                &document.object,
                version,
                &outputs,
                &owners,
                &mut ir,
                &mut losses,
            )?;
            annotations.append(history.annotations.build())?;
            unread.document = history.unread;
            unread.joints = history.unread_joints;
            // A section with a record of its own is marked there.
            if document
                .header
                .sections
                .iter()
                .map(String::as_str)
                .any(|name| !DECODED_SECTIONS.contains(&name) && !SECTION_RECORDS.contains(&name))
            {
                unread.document.extend(UNKNOWN_CONTENT);
            }
            losses.extend(crate::canvas::canvases(
                ctx,
                source.package.as_ref(),
                &document.object,
                &mut ir,
            )?);
            losses.extend(crate::notes::notes(ctx, &document.object, &mut ir)?);
            losses.extend(crate::points::clouds(
                ctx,
                source.package.as_ref(),
                &document.object,
                &mut ir,
            )?);
        }
    }
    ir.finalize();
    let mut source_fidelity =
        SourceFidelity::with_annotations(annotations, Sha256Digest::digest(root.window()));
    if !ctx.container_only() {
        let records = retained_records(ctx, &source, decodes_model.then_some(&unread))?;
        source_fidelity.attach_native_unknown_records(&mut ir, FORMAT, records, ctx)?;
        // The whole file, so that an unedited design is written back byte for
        // byte. Only the writer reads it, and it needs the whole document.
        if ctx.depth() == DecodeDepth::Design {
            let bytes = root.window();
            ctx.retain_bytes(
                u64_from_index(bytes.len()),
                "retain SolidCraft source image",
            )?;
            source_fidelity.retain_unknown_records(
                FORMAT,
                [UnknownRecord::retained(
                    crate::writer::source_image_id(),
                    0,
                    bytes.to_vec(),
                    Vec::new(),
                )],
            )?;
        }
    }
    let mut body = DecodeBody::new(DecodeTransfer::at(ctx.depth(), geometry_transferred));
    body.losses = losses;
    Ok(Decoded {
        ir,
        body,
        source_fidelity,
    })
}

/// The document sections that decode into neutral records with the history.
/// Their content that has no neutral record stays in a retained section
/// record, or is named by a loss of its own.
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
];

/// The document sections that have a retained record of their own, so that
/// the application data keeps its identity through a rewrite.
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
    "next_component_color_index",
    "appearances",
    "visibility",
    "assembly",
    "named_views",
];

/// The losses for the document content that this decoder retains without
/// decoding. The parameters decode with the history.
fn document_losses(header: &Header, decodes_model: bool, decodes_history: bool) -> Vec<LossNote> {
    let mut losses = Vec::new();
    // The changes a design lists as pending that this decoder does not read.
    let unread: Vec<&str> = header
        .pending
        .iter()
        .map(String::as_str)
        .filter(|change| *change != "joint-lateral-offsets")
        .collect();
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
        .filter(|section| !(decodes_model && DECODED_SECTIONS.contains(section)))
        .collect();
    if !undecoded.is_empty() {
        losses.push(SolidcraftLossCode::DocumentSectionUndecoded.note(format!(
            "document sections retained without decoding: {}",
            undecoded.join(", ")
        )));
    }
    losses
}

/// Whether the container holds both members of a model cache.
fn has_cache(package: &Package<'_>) -> bool {
    package.contains(crate::cache::MANIFEST_MEMBER)
        && package.contains(crate::cache::PAYLOAD_MEMBER)
}

/// The losses for the container members that this decoder retains without
/// decoding.
fn package_losses(package: &Package<'_>, has_document: bool) -> Vec<LossNote> {
    let mut losses = Vec::new();
    let mut payloads: BTreeMap<BlobKind, usize> = BTreeMap::new();
    let mut cache = false;
    let mut retained = Vec::new();
    for (name, role) in package.roles() {
        match role {
            MemberRole::Blob(blob) => *payloads.entry(blob.kind).or_default() += 1,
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
    if !payloads.is_empty() {
        losses.push(SolidcraftLossCode::PayloadUndecoded.note(format!(
            "blob payloads retained without decoding: {}",
            payloads
                .iter()
                .map(|(kind, count)| format!("{count} {}", kind.extension()))
                .collect::<Vec<_>>()
                .join(", ")
        )));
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
    /// Whether the `assembly` section holds unread joints.
    joints: bool,
}

impl Unread {
    fn nothing_read() -> Self {
        Self {
            document: UNKNOWN_CONTENT.into(),
            cache: UNKNOWN_CONTENT.into(),
            joints: true,
        }
    }

    /// The classes that the member with `role` holds undecoded.
    fn of_member(&self, role: &MemberRole) -> BTreeSet<ArenaClass> {
        match role {
            MemberRole::Marker | MemberRole::ThumbnailKey => BTreeSet::new(),
            MemberRole::Document => self.document.clone(),
            MemberRole::ModelManifest | MemberRole::ModelBodies => self.cache.clone(),
            // The canvases and the point clouds decode with the model.
            MemberRole::Blob(blob) => match blob.kind {
                BlobKind::Png | BlobKind::Jpeg | BlobKind::Points => BTreeSet::new(),
                BlobKind::Step | BlobKind::Mesh | BlobKind::Hdr | BlobKind::Texture => {
                    [ArenaClass::Model].into()
                }
            },
            MemberRole::Drawing | MemberRole::Preview | MemberRole::Thumbnail => {
                [ArenaClass::Model].into()
            }
            MemberRole::Cache
            | MemberRole::Plugin
            | MemberRole::Provenance
            | MemberRole::Other => UNKNOWN_CONTENT.into(),
        }
    }

    /// The classes that the record of the document section `name` holds
    /// undecoded.
    fn of_section(&self, name: &str) -> BTreeSet<ArenaClass> {
        if !DECODED_SECTIONS.contains(&name) {
            UNKNOWN_CONTENT.into()
        } else if name == "assembly" && self.joints {
            [ArenaClass::Design].into()
        } else {
            BTreeSet::new()
        }
    }
}

/// One unknown record per container member, or one for the whole plain JSON
/// document, each holding its expanded bytes and marked with the classes that
/// `unread` gives it, or as unknown content where the decoder read none of it.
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
                    Some(unread) => unread.of_member(role),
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
                    unread
                        .map_or_else(|| UNKNOWN_CONTENT.into(), |unread| unread.of_section(name)),
                ),
            );
        }
    }
    Ok(records)
}
