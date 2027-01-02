// SPDX-License-Identifier: Apache-2.0
//! Packages of a STEP Part 21 exchange: GZIP streams and ZIP archives.

#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use cadmpeg_core::container::ContainerRole;

use std::collections::HashMap;
use std::path::Path;

use cadmpeg_container::{compression, ArchiveSnapshot, MemberPath};
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::text::percent_decoded;
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;

use crate::dialect::refuse_alternate_encoding;
use crate::encodings::{
    is_ap242_bo_model_xml, is_ap242_domain_model_xml, is_ap242_xml, is_part26_hdf5, is_part28_xml,
    part21_schema_kind, starts_with_step_magic, Part21SchemaKind,
};
use crate::loss::StepLossCode;

pub(crate) mod recovery;
mod root_index;

pub(crate) const ROOT_NAME: &str = "ISO-10303.p21";

const ESCAPES_ROOT: &str = "its path leaves the archive root";
const LISTED_ROOTS: usize = 16;

/// Where the declared root choices of a STEP source came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArchiveRootSource {
    /// A bare or GZIP-compressed exchange rather than a ZIP archive.
    SingleStream,
    /// The member `ISO-10303.p21` at the ZIP archive root (ISO 10303-21 Annex A.4).
    AnnexA4,
    /// The `[root files] Names` entry of `stpa.ini` at the ZIP archive root.
    StpaIndex,
    /// Exchange member(s) scanned from the ZIP archive when neither `ISO-10303.p21`
    /// nor `stpa.ini` is present.
    ArchiveScan,
}

/// Encoding classification of a declared archive root member.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArchiveRootKind {
    /// ISO 10303-21 clear-text exchange.
    Part21,
    /// AP242 Business Object Model XML (ISO/TS 10303-3001).
    Ap242BoModelXml,
    /// AP242 Domain Model XML (ISO/TS 10303-4442).
    Ap242DomainModelXml,
    /// STEP Part 28 XML encoding (recognized, unsupported).
    Part28Xml,
    /// STEP Part 26 binary/HDF5 encoding (recognized, unsupported).
    Part26Hdf5,
    /// Present in the archive, but its leading bytes match no recognized STEP encoding.
    Unrecognized,
    /// Declared as a root, but absent from the archive.
    Missing,
    /// Present in the archive, but its leading bytes could not be read without full decode.
    Unreadable,
}

/// One declared root exchange choice in a STEP archive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchiveRootChoice {
    /// Archive member path using `/`.
    pub name: String,
    /// Encoding classification inferred from the member's leading bytes.
    pub kind: ArchiveRootKind,
}

/// Root exchange choices discovered in a STEP package before decoding geometry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchiveRoots {
    /// Where the root declaration came from.
    pub source: ArchiveRootSource,
    /// Declared archive root choices in declaration or archive order.
    ///
    /// Empty for [`ArchiveRootSource::SingleStream`].
    pub choices: Vec<ArchiveRootChoice>,
    /// Root names repeated in `stpa.ini`, in order of each duplicate occurrence.
    pub duplicates: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ReferenceTarget<'a> {
    Internal {
        member: String,
        query: Option<&'a str>,
        fragment: Option<&'a str>,
    },
    External,
}

/// Whether `name` is a member that names the root of a STEP package: the root
/// itself, the index that names it, or an AP242 XML (`.stpx`) file.
pub(crate) fn names_root(name: &str) -> bool {
    name == ROOT_NAME || root_index::is_index(name) || extension_is(name, "stpx")
}

/// Whether a ZIP member is a STEP Part 21 or AP242 XML exchange: by its first
/// bytes, or by its extension where those cannot be read. IFC schemas and
/// truncated `.ifc` members yield to the IFC codec.
pub(crate) fn is_exchange_member(name: &str, start: Option<&[u8]>) -> bool {
    match start {
        Some(bytes) => {
            if is_ap242_xml(bytes) {
                return true;
            }
            if !starts_with_step_magic(bytes) {
                return false;
            }
            match part21_schema_kind(bytes) {
                Part21SchemaKind::Ifc => false,
                Part21SchemaKind::NonIfc => true,
                Part21SchemaKind::Unknown => !extension_is(name, "ifc"),
            }
        }
        None => has_exchange_extension(name),
    }
}

/// An opened STEP source classified as Part 21 or AP242 XML.
pub(crate) enum OpenedSource<'a> {
    Part21(OpenedExchange<'a>),
    Stpx(OpenedExchange<'a>),
}

/// Lists the declared root exchange(s) of `source` without decoding geometry.
pub(crate) fn list_roots(
    ctx: &DecodeContext<'_>,
    source: View<'_>,
) -> Result<ArchiveRoots, CodecError> {
    let bytes = source.window();
    if compression::is_gzip(bytes)
        || !ArchiveSnapshot::is_archive(bytes, |prefix| {
            starts_with_step_magic(prefix) || is_ap242_xml(prefix)
        })
    {
        return Ok(ArchiveRoots {
            source: ArchiveRootSource::SingleStream,
            choices: Vec::new(),
            duplicates: Vec::new(),
        });
    }
    let archive = open_snapshot(ctx, source)?;
    if let Some(entry) = archive.entry(ROOT_NAME) {
        let kind = classify_root_kind(archive.member_start(ctx, entry)?.as_deref());
        return Ok(ArchiveRoots {
            source: ArchiveRootSource::AnnexA4,
            choices: vec![ArchiveRootChoice {
                name: ROOT_NAME.to_owned(),
                kind,
            }],
            duplicates: Vec::new(),
        });
    }
    if let Some(index) = archive
        .entries()
        .iter()
        .find(|entry| root_index::is_index(&entry.name))
    {
        let text = archive.open_owned(ctx, &index.name)?;
        let declared = root_index::declared_roots(&String::from_utf8_lossy(&text));
        let mut choices = Vec::new();
        choices
            .try_reserve_exact(declared.names.len())
            .map_err(|_| CodecError::malformed("stpa.ini root list exceeds available memory"))?;
        for name in declared.names {
            let kind = match archive.entry(&name) {
                None => ArchiveRootKind::Missing,
                Some(entry) => classify_root_kind(archive.member_start(ctx, entry)?.as_deref()),
            };
            choices.push(ArchiveRootChoice { name, kind });
        }
        return Ok(ArchiveRoots {
            source: ArchiveRootSource::StpaIndex,
            choices,
            duplicates: declared.duplicates,
        });
    }
    let mut choices = Vec::new();
    for entry in archive.entries() {
        let start = archive.member_start(ctx, entry)?;
        if is_exchange_member(&entry.name, start.as_deref()) {
            choices.push(ArchiveRootChoice {
                name: entry.name.clone(),
                kind: classify_root_kind(start.as_deref()),
            });
        }
    }
    Ok(ArchiveRoots {
        source: ArchiveRootSource::ArchiveScan,
        choices,
        duplicates: Vec::new(),
    })
}

fn classify_root_kind(start: Option<&[u8]>) -> ArchiveRootKind {
    let Some(bytes) = start else {
        return ArchiveRootKind::Unreadable;
    };
    if is_part26_hdf5(bytes) {
        ArchiveRootKind::Part26Hdf5
    } else if is_part28_xml(bytes) {
        ArchiveRootKind::Part28Xml
    } else if is_ap242_bo_model_xml(bytes) {
        ArchiveRootKind::Ap242BoModelXml
    } else if is_ap242_domain_model_xml(bytes) {
        ArchiveRootKind::Ap242DomainModelXml
    } else if starts_with_step_magic(bytes) {
        ArchiveRootKind::Part21
    } else {
        ArchiveRootKind::Unrecognized
    }
}

/// Opens the root exchange of `source`, refusing Part 26/28 alternate
/// encodings and dispatching AP242 BO-Model and Domain Model XML separately.
pub(crate) fn open_any<'a>(
    ctx: &DecodeContext<'a>,
    source: View<'a>,
) -> Result<OpenedSource<'a>, CodecError> {
    open_selected(ctx, source, None)
}

/// Opens the declared root exchange `selected_root` (when `Some`) or the sole
/// root exchange (when `None`) of `source`, refusing Part 26/28 alternate
/// encodings and dispatching AP242 BO-Model and Domain Model XML separately.
pub(crate) fn open_selected<'a>(
    ctx: &DecodeContext<'a>,
    source: View<'a>,
    selected_root: Option<&str>,
) -> Result<OpenedSource<'a>, CodecError> {
    let bytes = source.window();
    let opened = if compression::is_gzip(bytes) {
        if let Some(requested) = selected_root {
            return Err(CodecError::WrongFormat(format!(
                "cannot select archive root {requested:?}: source is a GZIP stream, not a STEP ZIP archive"
            )));
        }
        OpenedExchange {
            text: compression::inflate_gzip(ctx, source)?,
            package: Package::Gzip,
        }
    } else if ArchiveSnapshot::is_archive(bytes, |prefix| {
        starts_with_step_magic(prefix) || is_ap242_xml(prefix)
    }) {
        open_zip(ctx, source, selected_root)?
    } else {
        if let Some(requested) = selected_root {
            return Err(CodecError::WrongFormat(format!(
                "cannot select archive root {requested:?}: source is not a STEP ZIP archive"
            )));
        }
        OpenedExchange {
            text: source,
            package: Package::Bare,
        }
    };
    let text = opened.text.window();
    refuse_alternate_encoding(text)?;
    if is_ap242_xml(text) {
        return Ok(OpenedSource::Stpx(opened));
    }
    if matches!(opened.package, Package::Bare | Package::Gzip) && !starts_with_step_magic(text) {
        return Err(CodecError::WrongFormat("missing ISO-10303-21 magic".into()));
    }
    Ok(OpenedSource::Part21(opened))
}

/// A Part 21 exchange and the package that it was read from.
pub(crate) struct OpenedExchange<'a> {
    /// The clear text of the exchange.
    pub(crate) text: View<'a>,
    pub(crate) package: Package<'a>,
}

pub(crate) enum Package<'a> {
    Bare,
    Gzip,
    Zip(ZipPackage<'a>),
}

pub(crate) struct ZipPackage<'a> {
    pub(crate) archive: ArchiveSnapshot<'a>,
    pub(crate) root_name: String,
    pub(crate) data_start: u64,
    pub(crate) excluded_roots: Vec<String>,
}

/// Loss notes explicitly reporting declared roots excluded by root selection.
pub(crate) fn excluded_root_losses(zip: &ZipPackage<'_>) -> Vec<LossNote> {
    zip.excluded_roots
        .iter()
        .map(|excluded| {
            StepLossCode::ContainerRootExcluded.note(format!(
                "declared archive root {excluded:?} was excluded because {:?} was selected",
                zip.root_name
            ))
        })
        .collect()
}

fn open_snapshot<'a>(
    ctx: &DecodeContext<'a>,
    source: View<'a>,
) -> Result<ArchiveSnapshot<'a>, CodecError> {
    let archive = ArchiveSnapshot::new(ctx, source)?;
    for entry in archive.entries() {
        if MemberPath::of(&entry.name) == MemberPath::Unsafe {
            return Err(CodecError::malformed(format_args!(
                "unsafe STEP ZIP entry path {:?}",
                entry.name
            )));
        }
    }
    Ok(archive)
}

struct RootSelection {
    root_name: String,
    excluded_roots: Vec<String>,
}

fn open_zip<'a>(
    ctx: &DecodeContext<'a>,
    source: View<'a>,
    selected_root: Option<&str>,
) -> Result<OpenedExchange<'a>, CodecError> {
    let archive = open_snapshot(ctx, source)?;
    let selection = resolve_root_selection(ctx, &archive, selected_root)?;
    let text = archive.open(ctx, &selection.root_name)?;
    let data_start = archive
        .entry(&selection.root_name)
        .and_then(|entry| entry.data_start)
        .ok_or_else(|| CodecError::malformed("STEP ZIP root has no readable local frame"))?;
    Ok(OpenedExchange {
        text,
        package: Package::Zip(ZipPackage {
            archive,
            root_name: selection.root_name,
            data_start,
            excluded_roots: selection.excluded_roots,
        }),
    })
}

/// Resolves the root exchange: the member that Part 21 names, then the one(s)
/// that the index names, then the Part 21 member(s) in the archive.
fn resolve_root_selection(
    ctx: &DecodeContext<'_>,
    archive: &ArchiveSnapshot<'_>,
    selected_root: Option<&str>,
) -> Result<RootSelection, CodecError> {
    if let Some(requested) = selected_root {
        if MemberPath::of(requested) == MemberPath::Unsafe {
            return Err(CodecError::malformed(format_args!(
                "unsafe STEP ZIP root path {requested:?}"
            )));
        }
    }
    if archive.entry(ROOT_NAME).is_some() {
        if let Some(requested) = selected_root {
            if requested != ROOT_NAME {
                return Err(CodecError::malformed(format_args!(
                    "requested root {requested:?} is not the Annex A.4 root {ROOT_NAME:?}"
                )));
            }
        }
        return Ok(RootSelection {
            root_name: ROOT_NAME.to_owned(),
            excluded_roots: Vec::new(),
        });
    }
    let index = archive
        .entries()
        .iter()
        .find(|entry| root_index::is_index(&entry.name));
    if let Some(index) = index {
        let text = archive.open_owned(ctx, &index.name)?;
        let declared = root_index::declared_roots(&String::from_utf8_lossy(&text));
        if !declared.duplicates.is_empty() {
            let mut duplicates = declared.duplicates;
            let count = duplicates.len();
            duplicates.truncate(LISTED_ROOTS);
            return Err(CodecError::malformed(format_args!(
                "{:?} repeats root file(s) ({count}): {duplicates:?}",
                index.name
            )));
        }
        if declared.names.is_empty() {
            return Err(CodecError::malformed(format_args!(
                "{:?} names no root file",
                index.name
            )));
        }
        let Some(requested) = selected_root else {
            let root = sole_root(declared.names)?.ok_or_else(|| {
                CodecError::malformed(format_args!("{:?} names no root file", index.name))
            })?;
            if archive.entry(&root).is_none() {
                return Err(CodecError::malformed(format_args!(
                    "{:?} names the root file {root:?}, which the archive does not have",
                    index.name
                )));
            }
            return Ok(RootSelection {
                root_name: root,
                excluded_roots: Vec::new(),
            });
        };
        if !declared.names.iter().any(|name| name == requested) {
            let mut listed = declared.names;
            listed.truncate(LISTED_ROOTS);
            return Err(CodecError::malformed(format_args!(
                "{:?} does not declare the root file {requested:?}; declared roots: {listed:?}",
                index.name
            )));
        }
        if archive.entry(requested).is_none() {
            return Err(CodecError::malformed(format_args!(
                "{:?} names the root file {requested:?}, which the archive does not have",
                index.name
            )));
        }
        let excluded_roots = declared
            .names
            .into_iter()
            .filter(|name| name != requested)
            .collect();
        return Ok(RootSelection {
            root_name: requested.to_owned(),
            excluded_roots,
        });
    }
    let mut exchanges = Vec::new();
    for entry in archive.entries() {
        if is_exchange_member(&entry.name, archive.member_start(ctx, entry)?.as_deref()) {
            exchanges.push(entry.name.clone());
        }
    }
    if exchanges.is_empty() {
        return Err(CodecError::WrongFormat(format!(
            "STEP ZIP has no root: no member {ROOT_NAME}, no {}, and no Part 21 member",
            root_index::NAME
        )));
    }
    let Some(requested) = selected_root else {
        let root = sole_root(exchanges)?.ok_or_else(|| {
            CodecError::WrongFormat(format!(
                "STEP ZIP has no root: no member {ROOT_NAME}, no {}, and no Part 21 member",
                root_index::NAME
            ))
        })?;
        return Ok(RootSelection {
            root_name: root,
            excluded_roots: Vec::new(),
        });
    };
    if !exchanges.iter().any(|name| name == requested) {
        exchanges.truncate(LISTED_ROOTS);
        return Err(CodecError::malformed(format_args!(
            "archive has no declared root {requested:?}; declared roots: {exchanges:?}"
        )));
    }
    let excluded_roots = exchanges
        .into_iter()
        .filter(|name| name != requested)
        .collect();
    Ok(RootSelection {
        root_name: requested.to_owned(),
        excluded_roots,
    })
}

fn sole_root(mut names: Vec<String>) -> Result<Option<String>, CodecError> {
    let count = names.len();
    if count > 1 {
        names.truncate(LISTED_ROOTS);
        return Err(CodecError::NotImplemented(format!(
            "STEP package with {count} root exchanges; it needs one: {names:?}"
        )));
    }
    Ok(names.pop())
}

fn resolve_uri<'a>(
    base_member: &'a str,
    uri: &'a str,
) -> Result<ReferenceTarget<'a>, &'static str> {
    if has_uri_scheme(uri) || uri.starts_with("//") {
        return Ok(ReferenceTarget::External);
    }
    let (uri, fragment) = uri
        .split_once('#')
        .map_or((uri, None), |(uri, fragment)| (uri, Some(fragment)));
    if fragment.is_some_and(|fragment| fragment.contains('#')) {
        return Err("its fragment holds a second `#`");
    }
    let (path, query) = uri
        .split_once('?')
        .map_or((uri, None), |(path, query)| (path, Some(query)));
    if path.starts_with('/') {
        return Err(ESCAPES_ROOT);
    }
    let mut components = Vec::new();

    if let Some((directory, _)) = base_member.rsplit_once('/') {
        for component in directory.split('/') {
            components.push(component);
        }
    }
    if path.is_empty() {
        return Ok(ReferenceTarget::Internal {
            member: base_member.to_owned(),
            query,
            fragment,
        });
    }
    for component in path.split('/') {
        match component {
            "" => {
                return Err("its path has an empty component");
            }
            "." => {}
            ".." => {
                if components.pop().is_none() {
                    return Err(ESCAPES_ROOT);
                }
            }
            component => components.push(component),
        }
    }
    if components.is_empty() {
        return Err("its path names the archive root");
    }
    Ok(ReferenceTarget::Internal {
        member: components.join("/"),
        query,
        fragment,
    })
}

/// Resolves a relative member path from `zip.root_name`'s directory strictly
/// inside `zip.archive`, rejecting URI schemes, absolute paths, NUL bytes,
/// directory escapes, queries/fragments, directories, and self-references.
pub(crate) fn resolve_package_member<'a>(
    zip: &'a ZipPackage<'_>,
    raw_path: &str,
) -> Result<&'a str, &'static str> {
    if raw_path.is_empty() {
        return Err("the path is empty");
    }
    if raw_path.contains('\0') {
        return Err("the path contains a NUL byte");
    }
    let normalized = if raw_path.contains('\\') {
        std::borrow::Cow::Owned(raw_path.replace('\\', "/"))
    } else {
        std::borrow::Cow::Borrowed(raw_path)
    };
    let ReferenceTarget::Internal {
        member,
        query,
        fragment,
    } = resolve_uri(&zip.root_name, &normalized)?
    else {
        return Err("it addresses an external URI");
    };
    if query.is_some() || fragment.is_some() {
        return Err("it contains a query or fragment");
    }
    let decoded = percent_decoded(&member);
    if let Some(decoded_path) = decoded.as_deref() {
        if MemberPath::of(decoded_path) == MemberPath::Unsafe {
            return Err(ESCAPES_ROOT);
        }
    }
    let entry = decoded
        .as_deref()
        .and_then(|name| zip.archive.entry(name))
        .or_else(|| zip.archive.entry(&member))
        .ok_or("the archive has no such member")?;
    if entry.name.ends_with('/') {
        return Err("it names a directory");
    }
    if entry.name == zip.root_name {
        return Err("it references the root exchange itself");
    }
    Ok(entry.name.as_str())
}

#[derive(Debug, Default)]
pub(crate) struct RootReferences {
    pub(crate) notes: Vec<String>,
    pub(crate) losses: Vec<LossNote>,
}

pub(crate) fn root_references(
    package: &ZipPackage<'_>,
    exchange: &crate::parse::Exchange,
) -> RootReferences {
    // CE-02: Annex A.4 makes subsidiary access a root reference operation;
    // this pass records the binding and does not import a subsidiary graph.
    let archive = &package.archive;
    let anchors = anchor_targets(exchange);
    let mut references = RootReferences::default();
    for reference in exchange.references() {
        let name = reference.name;
        let uri = forwarded_reference_uri(&anchors, &reference.uri);

        let target = resolve_uri(&package.root_name, uri).and_then(|target| match target {
            ReferenceTarget::Internal {
                member,
                query,
                fragment,
            } => {
                let entry = percent_decoded(&member)
                    .and_then(|name| archive.entry(&name))
                    .or_else(|| archive.entry(&member))
                    .ok_or("the archive has no such member")?;
                Ok(reference_note(
                    "internal resource ",
                    name,
                    &entry.name,
                    query,
                    fragment,
                ))
            }
            ReferenceTarget::External => {
                Ok(reference_note("external resource ", name, uri, None, None))
            }
        });
        match target {
            Ok(note) => references.notes.push(note),
            Err(reason) => references
                .losses
                .push(StepLossCode::ContainerReferenceUnresolved.note(format!(
                    "root reference {name} to {uri:?} resolves to `$`: {reason}"
                ))),
        }
    }
    references
}

fn reference_note(
    prefix: &str,
    name: crate::parse::ReferenceName,
    target: &str,
    query: Option<&str>,
    fragment: Option<&str>,
) -> String {
    let (marker, id) = match name {
        crate::parse::ReferenceName::Entity(id) => ('#', id),
        crate::parse::ReferenceName::Value(id) => ('@', id),
    };
    let mut note = format!("{prefix}{marker}{id} -> {target}");
    if let Some(query) = query {
        note.push('?');
        note.push_str(query);
    }
    if let Some(fragment) = fragment {
        note.push('#');
        note.push_str(fragment);
    }
    note
}

fn anchor_targets(exchange: &crate::parse::Exchange) -> HashMap<&str, &crate::parse::Value> {
    exchange
        .anchors()
        .iter()
        .map(|anchor| (anchor.name.as_str(), &anchor.value))
        .collect()
}

fn forwarded_reference_uri<'a>(
    anchors: &HashMap<&str, &'a crate::parse::Value>,
    uri: &'a str,
) -> &'a str {
    let Some(fragment) = uri.strip_prefix('#') else {
        return uri;
    };
    match anchors.get(fragment) {
        Some(crate::parse::Value::Resource(target)) => target.as_str(),
        _ => uri,
    }
}

fn has_uri_scheme(uri: &str) -> bool {
    let Some(colon) = uri.find(':') else {
        return false;
    };
    let Some(scheme) = uri.get(..colon) else {
        return false;
    };
    scheme
        .as_bytes()
        .first()
        .is_some_and(u8::is_ascii_alphabetic)
        && scheme
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'-' | b'.'))
}

pub(crate) fn classify_entry(name: &str, root_name: &str) -> ContainerRole {
    match name {
        _ if name == root_name => ContainerRole::RootExchange,
        _ if name.ends_with('/') => ContainerRole::Directory,
        _ if has_exchange_extension(name) => ContainerRole::SubsidiaryExchange,
        _ if extension_is(name, "zip") => ContainerRole::NestedArchive,
        _ => ContainerRole::Ancillary,
    }
}

fn has_exchange_extension(name: &str) -> bool {
    ["p21", "step", "stp", "stpx"]
        .into_iter()
        .any(|extension| extension_is(name, extension))
}

fn extension_is(name: &str, expected: &str) -> bool {
    Path::new(name)
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case(expected))
}

#[cfg(test)]
pub(crate) mod tests;
