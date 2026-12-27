// SPDX-License-Identifier: Apache-2.0
//! Packages of a STEP Part 21 exchange: GZIP streams and ZIP archives.

use cadmpeg_core::container::ContainerRole;

use std::collections::HashMap;
use std::path::Path;

use cadmpeg_container::{compression, ArchiveSnapshot, MemberPath};
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::text::percent_decoded;
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;

use crate::dialect::refuse_alternate_encoding;
use crate::encodings::{is_ap242_xml, starts_with_step_magic};
use crate::loss::StepLossCode;

pub(crate) mod recovery;
mod root_index;

pub(crate) const ROOT_NAME: &str = "ISO-10303.p21";

const ESCAPES_ROOT: &str = "its path leaves the archive root";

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
/// bytes, or by its extension where those cannot be read.
pub(crate) fn is_exchange_member(name: &str, start: Option<&[u8]>) -> bool {
    start.map_or_else(
        || has_exchange_extension(name),
        |bytes| starts_with_step_magic(bytes) || is_ap242_xml(bytes),
    )
}

/// An opened STEP source classified as Part 21 or AP242 XML.
pub(crate) enum OpenedSource<'a> {
    Part21(OpenedExchange<'a>),
    Stpx(OpenedExchange<'a>),
}

/// Opens the root exchange of `source`, refusing Part 26/28 alternate
/// encodings and dispatching AP242 BO-Model and Domain Model XML separately.
pub(crate) fn open_any<'a>(
    ctx: &DecodeContext<'a>,
    source: View<'a>,
) -> Result<OpenedSource<'a>, CodecError> {
    let bytes = source.window();
    let opened = if compression::is_gzip(bytes) {
        OpenedExchange {
            text: compression::inflate_gzip(ctx, source)?,
            package: Package::Gzip,
        }
    } else if ArchiveSnapshot::is_archive(bytes, |prefix| {
        starts_with_step_magic(prefix) || is_ap242_xml(prefix)
    }) {
        open_zip(ctx, source)?
    } else {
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
}

fn open_zip<'a>(
    ctx: &DecodeContext<'a>,
    source: View<'a>,
) -> Result<OpenedExchange<'a>, CodecError> {
    let archive = ArchiveSnapshot::new(ctx, source)?;
    for entry in archive.entries() {
        if MemberPath::of(&entry.name) == MemberPath::Unsafe {
            return Err(CodecError::malformed(format_args!(
                "unsafe STEP ZIP entry path {:?}",
                entry.name
            )));
        }
    }
    let root_name = root_name(ctx, &archive)?;
    let text = archive.open(ctx, &root_name)?;
    let data_start = archive
        .entry(&root_name)
        .and_then(|entry| entry.data_start)
        .ok_or_else(|| CodecError::malformed("STEP ZIP root has no readable local frame"))?;
    Ok(OpenedExchange {
        text,
        package: Package::Zip(ZipPackage {
            archive,
            root_name,
            data_start,
        }),
    })
}

/// The name of the root exchange: the member that Part 21 names, then the one
/// that the index names, then the only Part 21 member.
fn root_name(ctx: &DecodeContext<'_>, archive: &ArchiveSnapshot<'_>) -> Result<String, CodecError> {
    if archive.entry(ROOT_NAME).is_some() {
        return Ok(ROOT_NAME.to_owned());
    }
    let index = archive
        .entries()
        .iter()
        .find(|entry| root_index::is_index(&entry.name));
    if let Some(index) = index {
        let text = archive.open_owned(ctx, &index.name)?;
        let root = sole_root(root_index::root_files(&String::from_utf8_lossy(&text)))?.ok_or_else(
            || CodecError::malformed(format_args!("{:?} names no root file", index.name)),
        )?;
        if archive.entry(&root).is_none() {
            return Err(CodecError::malformed(format_args!(
                "{:?} names the root file {root:?}, which the archive does not have",
                index.name
            )));
        }
        return Ok(root);
    }
    let mut exchanges = Vec::new();
    for entry in archive.entries() {
        if is_exchange_member(&entry.name, archive.member_start(ctx, entry)?.as_deref()) {
            exchanges.push(entry.name.clone());
        }
    }
    sole_root(exchanges)?.ok_or_else(|| {
        CodecError::WrongFormat(format!(
            "STEP ZIP has no root: no member {ROOT_NAME}, no {}, and no Part 21 member",
            root_index::NAME
        ))
    })
}

fn sole_root(mut names: Vec<String>) -> Result<Option<String>, CodecError> {
    const LISTED: usize = 16;
    let count = names.len();
    if count > 1 {
        names.truncate(LISTED);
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
    let scheme = &uri[..colon];
    !scheme.is_empty()
        && scheme.as_bytes()[0].is_ascii_alphabetic()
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
