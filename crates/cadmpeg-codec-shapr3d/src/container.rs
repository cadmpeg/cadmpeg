// SPDX-License-Identifier: Apache-2.0
//! `Shapr3D` ZIP archive detection, opening, and container summary.

use cadmpeg_container::{ArchiveSnapshot, EntryRecord, PackageEvidence, ZipCompression};
use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::Confidence;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::{ContainerKind, ContainerSummary};
use serde_json::Value;

use crate::dialect;
use crate::loss::Shapr3dLossCode;
use crate::sqlite::{self, SqliteHeader, SQLITE_HEADER_LEN};

/// Primary `SQLite` workspace database member name.
pub(crate) const WORKSPACE_MEMBER: &str = "workspace";
/// Optional JSON revision sidecar member name.
pub(crate) const METADATA_MEMBER: &str = ".metadata";

/// Maximum uncompressed size admitted for the `.metadata` JSON sidecar.
// resource-cap: MAX_METADATA_BYTES = 2
const MAX_METADATA_BYTES: u64 = 64 * 1024;

/// Parsed fields from the optional `.metadata` JSON sidecar.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct SidecarMetadata {
    pub(crate) remote_id: Option<String>,
    pub(crate) revision_id: Option<i64>,
    pub(crate) change_seq_no: Option<i64>,
    pub(crate) local_change_count: Option<i64>,
}

/// An opened `Shapr3D` workspace archive whose `workspace` header was verified.
pub(crate) struct OpenedArchive<'a> {
    pub(crate) snapshot: ArchiveSnapshot<'a>,
    pub(crate) sqlite_header: SqliteHeader,
    pub(crate) metadata: Option<SidecarMetadata>,
    pub(crate) losses: Vec<LossNote>,
}

/// Prefix detection for `Shapr3D` `.shapr` archives.
pub(crate) fn detect(ctx: &DecodeContext<'_>, prefix: View<'_>) -> Result<Confidence, CodecError> {
    Ok(
        match PackageEvidence::read(
            ctx,
            prefix.window(),
            |name| name == WORKSPACE_MEMBER,
            sqlite::is_header_prefix,
        )? {
            PackageEvidence::Signed => Confidence::High,
            PackageEvidence::Named | PackageEvidence::Listed => Confidence::Medium,
            PackageEvidence::Zip => Confidence::Low,
            PackageEvidence::None => Confidence::No,
        },
    )
}

/// Whole-input detection when the prefix alone did not resolve a `Shapr3D` archive.
pub(crate) fn detect_whole(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
) -> Result<Confidence, CodecError> {
    let snapshot = match ArchiveSnapshot::new(ctx, root) {
        Ok(snapshot) => snapshot,
        Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
        Err(_) => return Ok(Confidence::No),
    };
    let Some(entry) = snapshot.entry(WORKSPACE_MEMBER) else {
        return Ok(Confidence::No);
    };
    match probe_workspace_header(ctx, root, entry) {
        Ok(_) => Ok(Confidence::High),
        Err(error @ CodecError::ResourceLimit(_)) => Err(error),
        Err(_) => Ok(Confidence::No),
    }
}

/// Opens a `Shapr3D` archive, validates the `workspace` `SQLite` 3 header, and
/// reads `.metadata` when present.
pub(crate) fn open<'a>(
    ctx: &DecodeContext<'a>,
    root: View<'a>,
) -> Result<OpenedArchive<'a>, CodecError> {
    let snapshot = ArchiveSnapshot::new(ctx, root).map_err(|error| match error {
        CodecError::ResourceLimit(limit) => CodecError::ResourceLimit(limit),
        CodecError::Io(io) => CodecError::Io(io),
        _ => CodecError::WrongFormat("input is not a readable Shapr3D ZIP archive".into()),
    })?;
    let entry = snapshot.entry(WORKSPACE_MEMBER).ok_or_else(|| {
        CodecError::WrongFormat("Shapr3D archive does not contain a `workspace` member".into())
    })?;
    let sqlite_header = probe_workspace_header(ctx, root, entry)?;

    let mut losses = Vec::new();
    if let Some(reason) = snapshot.recovery_reason() {
        losses.push(
            Shapr3dLossCode::ContainerNoncanonical
                .note(format!("ZIP directory recovered: {reason}")),
        );
    }

    let metadata = read_metadata(ctx, &snapshot, &mut losses)?;

    Ok(OpenedArchive {
        snapshot,
        sqlite_header,
        metadata,
        losses,
    })
}

/// Builds a classified [`ContainerSummary`] for `cadmpeg inspect`.
pub(crate) fn summary(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
) -> Result<ContainerSummary, CodecError> {
    let opened = open(ctx, root)?;
    let mut declared = vec![(
        cadmpeg_core::nonblank_const!("sqlite_page_size"),
        opened.sqlite_header.page_size.to_string(),
    )];
    if opened.sqlite_header.declared_page_count > 0 {
        declared.push((
            cadmpeg_core::nonblank_const!("sqlite_page_count"),
            opened.sqlite_header.declared_page_count.to_string(),
        ));
    }
    if let Some(revision_id) = opened.metadata.as_ref().and_then(|meta| meta.revision_id) {
        declared.push((
            cadmpeg_core::nonblank_const!("revision_id"),
            revision_id.to_string(),
        ));
    }
    Ok(ContainerSummary::classified(
        dialect::layers(declared),
        ContainerKind::Zip,
        opened.snapshot.container_entries(entry_role),
        opened.losses,
        Vec::new(),
    ))
}

/// Maps archive member names to container summary roles.
pub(crate) fn entry_role(name: &str) -> ContainerRole {
    match name {
        WORKSPACE_MEMBER => ContainerRole::ModelData,
        METADATA_MEMBER => ContainerRole::Metadata,
        _ if name.ends_with('/') => ContainerRole::Directory,
        _ => ContainerRole::Other,
    }
}

fn probe_workspace_header(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
    entry: &EntryRecord,
) -> Result<SqliteHeader, CodecError> {
    if entry.encrypted {
        return Err(CodecError::NotImplemented(
            "encrypted Shapr3D workspace member is unsupported".into(),
        ));
    }
    let stored = entry.evidence(root).ok_or_else(|| {
        CodecError::WrongFormat("Shapr3D `workspace` member has no readable stored span".into())
    })?;
    match entry.compression {
        ZipCompression::Stored => sqlite::parse_header(stored),
        ZipCompression::Deflate => {
            let head = ctx
                .inflate_probe(stored, SQLITE_HEADER_LEN, false)?
                .ok_or_else(|| {
                    CodecError::WrongFormat(
                        "Shapr3D `workspace` deflate stream did not yield a SQLite header".into(),
                    )
                })?;
            sqlite::parse_header(View::over_retained(&head))
        }
        ZipCompression::Zstd | ZipCompression::Unsupported(_) => Err(CodecError::NotImplemented(
            "Shapr3D `workspace` uses an unsupported ZIP compression method".into(),
        )),
    }
}

fn read_metadata(
    ctx: &DecodeContext<'_>,
    snapshot: &ArchiveSnapshot<'_>,
    losses: &mut Vec<LossNote>,
) -> Result<Option<SidecarMetadata>, CodecError> {
    let Some(entry) = snapshot.entry(METADATA_MEMBER) else {
        return Ok(None);
    };
    if entry.encrypted
        || entry.uncompressed_size > MAX_METADATA_BYTES
        || !matches!(
            entry.compression,
            ZipCompression::Stored | ZipCompression::Deflate
        )
    {
        losses.push(
            Shapr3dLossCode::MetadataUnreadable
                .note("`.metadata` member exceeds admission bounds or uses an unsupported method"),
        );
        return Ok(None);
    }
    let view = match snapshot.open(ctx, METADATA_MEMBER) {
        Ok(view) => view,
        Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
        Err(error) => {
            losses.push(
                Shapr3dLossCode::MetadataUnreadable
                    .note(format!("`.metadata` member could not be expanded: {error}")),
            );
            return Ok(None);
        }
    };
    let Ok(text) = std::str::from_utf8(view.window()) else {
        losses.push(
            Shapr3dLossCode::MetadataUnreadable.note("`.metadata` member is not valid UTF-8"),
        );
        return Ok(None);
    };
    let value = match ctx.parse_json_value(text, "Shapr3D .metadata") {
        Ok(value) => value,
        Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
        Err(error) => {
            losses.push(
                Shapr3dLossCode::MetadataUnreadable
                    .note(format!("`.metadata` JSON could not be parsed: {error}")),
            );
            return Ok(None);
        }
    };
    let Some(object) = value.as_object() else {
        losses.push(
            Shapr3dLossCode::MetadataUnreadable.note("`.metadata` JSON root is not an object"),
        );
        return Ok(None);
    };
    Ok(Some(SidecarMetadata {
        remote_id: object
            .get("remoteID")
            .and_then(Value::as_str)
            .map(str::to_owned),
        revision_id: object.get("revisionID").and_then(Value::as_i64),
        change_seq_no: object.get("changeSeqNo").and_then(Value::as_i64),
        local_change_count: object.get("localChangeCount").and_then(Value::as_i64),
    }))
}

/// Inserts a non-blank key-value pair into an attribute map.
pub(crate) fn insert_attribute(
    attributes: &mut std::collections::BTreeMap<NonBlankString, String>,
    key: NonBlankString,
    value: String,
) {
    if !value.is_empty() {
        attributes.insert(key, value);
    }
}
