// SPDX-License-Identifier: Apache-2.0
//! Bounded ZIP admission and member views.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::error::Error;
use crate::loss::OnshapeLossCode;
use cadmpeg_container::{ArchiveSnapshot, EntryRecord, MemberPath, ZipCompression};
use cadmpeg_core::decode::{ArenaClass, DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::part::{
    dropped_with, Cause, DecodeParts, GivenUpPart, GivenUpRecord, Part,
};
use serde_json::Value;
use std::collections::BTreeMap;

const MEMBERS: usize = 4096;
const JSON_BYTES: u64 = 32 << 20;
const EXPANDED_BYTES: u64 = 256 << 20;
const DIRECTORY_BYTES: u64 = 16 << 20;
pub(super) const ROWS: usize = 10_000;
// resource-cap: MAX_REFERENCE_DEPTH = 2
pub(super) const MAX_REFERENCE_DEPTH: usize = 7;

const ARCHIVE_ENTRY_PART: &str = "archive-entry";

pub(super) struct Bundle<'a> {
    pub(super) snapshot: ArchiveSnapshot<'a>,
    pub(super) root: View<'a>,
    members: BTreeMap<String, View<'a>>,
    json: BTreeMap<String, Value>,
    pub(super) losses: Vec<LossNote>,
    pub(super) given_up: Vec<GivenUpPart>,
}
fn failure(detail: impl std::fmt::Display) -> Error {
    Error::Decode(format!("Onshape bundle: {detail}"))
}
fn over_limit(detail: impl std::fmt::Display) -> Error {
    Error::Refused {
        message: format!("Onshape bundle: {detail}"),
        schema: None,
    }
}
impl<'a> Bundle<'a> {
    pub(super) fn open(ctx: &DecodeContext<'a>, root: View<'a>) -> Result<Self, Error> {
        admit_directory(root)?;
        let snapshot = ArchiveSnapshot::with_repeated_names(ctx, root)?;
        if snapshot.recovery_reason().is_some() {
            return Err(failure("the ZIP directory is invalid"));
        }
        if snapshot.entries().len() > MEMBERS {
            return Err(over_limit("the member count exceeds the bundle limit"));
        }
        let manifest_entry = snapshot
            .entry("manifest.json")
            .ok_or_else(|| failure("manifest.json is missing"))?;
        if manifest_entry.uncompressed_size > JSON_BYTES {
            return Err(over_limit("the expanded data exceeds the bundle limit"));
        }
        if !matches!(
            manifest_entry.compression,
            ZipCompression::Stored | ZipCompression::Deflate
        ) {
            return Err(over_limit("the manifest compression method is unsupported"));
        }
        let manifest_view = snapshot.open(ctx, "manifest.json")?;
        let manifest_text = std::str::from_utf8(manifest_view.window())
            .map_err(|e| failure(format!("manifest.json: {e}")))?;
        let manifest = ctx.parse_json_value(manifest_text, "Onshape manifest")?;
        let mut prefixes: Vec<String> = manifest
            .get("elements")
            .and_then(Value::as_array)
            .filter(|elements| elements.len() <= ROWS)
            .into_iter()
            .flatten()
            .filter_map(|element| element.get("id").and_then(Value::as_str))
            .map(|id| format!("partstudios/{id}/"))
            .collect();
        if let Some(root) = studio_prefix("", &manifest) {
            if !prefixes.contains(&root) {
                prefixes.push(root);
            }
        }
        prefixes.extend(external_entries(&manifest).map(|(_, prefix)| format!("{prefix}/")));
        let mut members = BTreeMap::new();
        let mut json = BTreeMap::from([("manifest.json".to_owned(), manifest)]);
        let mut remaining = EXPANDED_BYTES;
        let mut losses = Vec::new();
        let mut given_up = Vec::new();
        let mut first_entry = BTreeMap::<&str, &EntryRecord>::new();
        let mut entries: Vec<_> = snapshot.entries().iter().collect();
        entries.sort_by_key(|entry| !reference_manifest(&entry.name));
        for entry in entries.into_iter().filter(|entry| !entry.is_folder()) {
            let name = &entry.name;
            let repeated = match first_entry.get(name.as_str()) {
                Some(first) => Some(first.same_member_as(entry, root)),
                None => {
                    first_entry.insert(name.as_str(), entry);
                    None
                }
            };
            let invalid_name = MemberPath::of(name) != MemberPath::File || name.contains(':');
            if repeated.is_some()
                || invalid_name
                || entry.encrypted
                || !matches!(
                    entry.compression,
                    ZipCompression::Stored | ZipCompression::Deflate
                )
            {
                if name == "manifest.json" {
                    return Err(failure(
                        "manifest name, repetition or compression is invalid",
                    ));
                }
                let note = OnshapeLossCode::MemberUnreadable.note(format!("{name}: invalid name, repeated name, encryption or unsupported method; omitted the member"));
                if repeated == Some(true) {
                    losses.push(note);
                } else {
                    let cause = if invalid_name || repeated.is_some() {
                        Cause::Unreadable
                    } else {
                        Cause::Undecoded
                    };
                    let why = coded(&note);
                    give_up_entry(
                        ctx,
                        root,
                        entry,
                        (cause, why),
                        false,
                        &mut losses,
                        &mut given_up,
                    )?;
                }
                continue;
            }
            let member_limit = if has_extension(name, "json") {
                JSON_BYTES
            } else {
                u64::MAX
            };
            let member_limit = if entry.compression == ZipCompression::Deflate {
                member_limit.min(ctx.per_expand_allowance())
            } else {
                member_limit
            };
            let member_limit = member_limit.min(remaining);
            if entry.uncompressed_size > member_limit {
                let why = format!(
                    "{name}: expanded member exceeds {member_limit} bytes; omitted the member"
                );
                give_up_entry(
                    ctx,
                    root,
                    entry,
                    (Cause::Undecoded, why),
                    true,
                    &mut losses,
                    &mut given_up,
                )?;
                continue;
            }
            remaining = remaining
                .checked_sub(entry.uncompressed_size)
                .ok_or_else(|| {
                    CodecError::malformed("expanded archive member exceeds remaining budget")
                })?;
            let data = if name == "manifest.json" {
                manifest_view
            } else {
                match ctx.run_part(|| snapshot.open(ctx, name))? {
                    Ok(data) => data,
                    Err(CodecError::ResourceLimit(limit))
                        if limit.scope == cadmpeg_core::decode::LimitScope::Part =>
                    {
                        let why = format!("{name}: {limit:?}; omitted the member");
                        give_up_entry(
                            ctx,
                            root,
                            entry,
                            (Cause::Undecoded, why),
                            true,
                            &mut losses,
                            &mut given_up,
                        )?;
                        continue;
                    }
                    Err(error @ CodecError::ResourceLimit(_)) => return Err(error.into()),
                    Err(error)
                        if prefixes
                            .iter()
                            .any(|prefix| name.strip_prefix(prefix) == Some("export.step")) =>
                    {
                        let cause = Cause::Unreadable.of(&error);
                        let why = coded(
                            &OnshapeLossCode::StepUnreadable
                                .note(format!("{name}: {error}; final geometry is missing")),
                        );
                        give_up_entry(
                            ctx,
                            root,
                            entry,
                            (cause, why),
                            false,
                            &mut losses,
                            &mut given_up,
                        )?;
                        continue;
                    }
                    Err(error) => {
                        let cause = Cause::Unreadable.of(&error);
                        let why = coded(
                            &OnshapeLossCode::MemberUnreadable
                                .note(format!("{name}: {error}; omitted the member")),
                        );
                        give_up_entry(
                            ctx,
                            root,
                            entry,
                            (cause, why),
                            false,
                            &mut losses,
                            &mut given_up,
                        )?;
                        continue;
                    }
                }
            };
            let length = cadmpeg_core::decode::u64_from_index(data.window().len());
            if has_extension(name, "json") && length > JSON_BYTES {
                let why = format!(
                    "{name}: expanded member exceeds {JSON_BYTES} bytes; omitted the member"
                );
                give_up_entry(
                    ctx,
                    root,
                    entry,
                    (Cause::Undecoded, why),
                    true,
                    &mut losses,
                    &mut given_up,
                )?;
                continue;
            }
            let captured = reference_manifest(name);
            if captured
                || prefixes.iter().any(|prefix| schema_response(name, prefix))
                || variable_studio_response(name)
                || (name.starts_with("assemblies/")
                    && (name.ends_with("/definition.json") || name.ends_with("/features.json")))
            {
                let parsed = match std::str::from_utf8(data.window()) {
                    Ok(text) => {
                        match ctx.run_part(|| ctx.parse_json_value(text, "Onshape JSON member"))? {
                            Ok(value) => Ok(value),
                            Err(CodecError::ResourceLimit(limit))
                                if limit.scope == cadmpeg_core::decode::LimitScope::Session =>
                            {
                                return Err(CodecError::ResourceLimit(limit).into())
                            }
                            Err(error @ CodecError::ResourceLimit(_)) => {
                                Err((error.to_string(), Cause::Undecoded))
                            }
                            Err(error) => Err((error.to_string(), Cause::Unreadable.of(&error))),
                        }
                    }
                    Err(error) => Err((error.to_string(), Cause::Unreadable)),
                };
                match parsed {
                    Ok(value) => {
                        if captured {
                            let folder = name.strip_suffix("manifest.json").unwrap_or_default();
                            prefixes.extend(studio_prefix(folder, &value));
                        }
                        json.insert(name.clone(), value);
                    }
                    Err((error, cause)) => {
                        let why = coded(
                            &OnshapeLossCode::MemberUnreadable
                                .note(format!("{name}: {error}; omitted the member")),
                        );
                        give_up_entry(
                            ctx,
                            root,
                            entry,
                            (cause, why),
                            cause == Cause::Undecoded,
                            &mut losses,
                            &mut given_up,
                        )?;
                        continue;
                    }
                }
            }
            members.insert(name.clone(), data);
        }
        Ok(Self {
            snapshot,
            root,
            members,
            json,
            losses,
            given_up,
        })
    }
    pub(super) fn view(&self, path: &str) -> Result<View<'a>, Error> {
        self.members
            .get(path)
            .copied()
            .ok_or_else(|| failure(format!("{path} is missing")))
    }
    pub(super) fn contains(&self, path: &str) -> bool {
        self.members.contains_key(path)
    }
    pub(super) fn omitted(&self, path: &str) -> bool {
        self.snapshot.entry(path).is_some() && !self.members.contains_key(path)
    }
    pub(super) fn json(&self, path: &str) -> Result<&Value, Error> {
        self.json
            .get(path)
            .ok_or_else(|| failure(format!("{path} is missing")))
    }
    pub(super) fn admit_microversions(
        &mut self,
        ctx: &DecodeContext<'_>,
        expected: &str,
        losses: &mut Vec<LossNote>,
        given_up: &mut Vec<GivenUpPart>,
    ) -> Result<(), Error> {
        let pins: BTreeMap<String, String> = self
            .json
            .iter()
            .filter_map(|(path, value)| {
                let folder = path.strip_suffix("manifest.json")?;
                let mid = value.get("document")?.get("microversion")?.as_str()?;
                Some((folder.to_owned(), mid.to_owned()))
            })
            .collect();
        let studios: Vec<(String, &str)> = self
            .json
            .iter()
            .filter_map(|(path, value)| {
                let folder = path.strip_suffix("manifest.json")?;
                Some((studio_prefix(folder, value)?, folder))
            })
            .collect();
        let mut omitted = Vec::new();
        for (path, value) in &self.json {
            if path.strip_suffix("manifest.json").is_some() {
                continue;
            }
            let external_pin = match self.json.get("manifest.json").and_then(|manifest| {
                external_entries(manifest).find_map(|(entry, prefix)| {
                    path.strip_prefix(prefix)
                        .filter(|tail| tail.starts_with('/'))
                        .map(|_| entry.get("microversionId").and_then(Value::as_str))
                })
            }) {
                Some(Some(pin)) => Some(pin),
                Some(None) => continue,
                None => None,
            };
            let owner = studios
                .iter()
                .filter(|(prefix, _)| path.starts_with(prefix.as_str()))
                .max_by_key(|(prefix, _)| prefix.len())
                .map(|(_, folder)| *folder)
                .or_else(|| {
                    pins.keys()
                        .filter(|folder| !folder.is_empty() && path.starts_with(folder.as_str()))
                        .max_by_key(|folder| folder.len())
                        .map(String::as_str)
                });
            let expected = match owner {
                Some("") | None => external_pin.unwrap_or(expected),
                Some(folder) => match pins.get(folder) {
                    Some(mid) => mid.as_str(),
                    None => {
                        let why = coded(&OnshapeLossCode::MemberUnreadable.note(format!(
                            "{path}: the referenced studio microversion is missing; omitted the member"
                        )));
                        self.give_up_member(
                            ctx,
                            path,
                            (Cause::Unreadable, why),
                            false,
                            losses,
                            given_up,
                        )?;
                        omitted.push(path.clone());
                        continue;
                    }
                },
            };
            for key in ["sourceMicroversion", "microversionId"] {
                if let Err(reason) = microversion(value, key, expected) {
                    let why = coded(
                        &OnshapeLossCode::MemberUnreadable
                            .note(format!("{path}: {reason}; omitted the member")),
                    );
                    self.give_up_member(
                        ctx,
                        path,
                        (Cause::Unreadable, why),
                        false,
                        losses,
                        given_up,
                    )?;
                    omitted.push(path.clone());
                    break;
                }
            }
        }
        for path in omitted {
            self.json.remove(&path);
            self.members.remove(&path);
        }
        Ok(())
    }
    pub(super) fn give_up_member(
        &self,
        ctx: &DecodeContext<'_>,
        path: &str,
        (cause, why): (Cause, String),
        kept: bool,
        losses: &mut Vec<LossNote>,
        given_up: &mut Vec<GivenUpPart>,
    ) -> Result<(), CodecError> {
        let Some(entry) = self.snapshot.entry(path) else {
            losses.push(GivenUpRecord::new(source_record(path), cause, why).loss());
            return Ok(());
        };
        let digest_only = kept && entry.compression == ZipCompression::Stored;
        give_up_entry(
            ctx,
            self.root,
            entry,
            (cause, why),
            digest_only,
            losses,
            given_up,
        )
    }
    pub(super) fn json_mut(&mut self) -> &mut BTreeMap<String, Value> {
        &mut self.json
    }
    pub(super) fn admit_topology(
        &mut self,
        ctx: &DecodeContext<'_>,
        losses: &mut Vec<LossNote>,
        given_up: &mut Vec<GivenUpPart>,
    ) -> Result<(), Error> {
        let mut count = 0usize;
        let mut omitted = Vec::new();
        for (path, response) in &self.json {
            if !path.contains("/bodydetails/") && !path.ends_with("/bodydetails.json") {
                continue;
            }
            let Some(bodies) = response.get("bodies").and_then(Value::as_array) else {
                continue;
            };
            let rows = (|| {
                let mut count = 0usize;
                let mut add = |length: usize| -> Option<()> {
                    if length > ROWS {
                        return None;
                    }
                    count = count.checked_add(length)?;
                    Some(())
                };
                add(bodies.len())?;
                for body in bodies {
                    for key in ["faces", "edges", "vertices"] {
                        if let Some(rows) = body.get(key).and_then(Value::as_array) {
                            add(rows.len())?;
                        }
                    }
                    if let Some(faces) = body.get("faces").and_then(Value::as_array) {
                        for face in faces {
                            if let Some(loops) = face.get("loops").and_then(Value::as_array) {
                                add(loops.len())?;
                                for boundary in loops {
                                    if let Some(coedges) =
                                        boundary.get("coedges").and_then(Value::as_array)
                                    {
                                        add(coedges.len())?;
                                    }
                                }
                            }
                        }
                    }
                }
                Some(count)
            })();
            if let Some(rows) = rows {
                count = count
                    .checked_add(rows)
                    .ok_or_else(|| failure("topology count overflow"))?;
            } else {
                omitted.push(path.clone());
            }
        }
        for path in omitted {
            self.json.remove(&path);
            let why = format!("{path}: topology exceeds the row limit; omitted the topology table");
            self.give_up_member(ctx, &path, (Cause::Undecoded, why), true, losses, given_up)?;
        }
        Ok(ctx.charge_entities(
            cadmpeg_core::decode::u64_from_index(count),
            "Onshape topology admission",
        )?)
    }
    pub(super) fn retain_assets(
        &self,
        ctx: &DecodeContext<'_>,
        ir: &mut cadmpeg_ir::CadIr,
    ) -> Result<Vec<cadmpeg_ir::report::loss::LossNote>, CodecError> {
        use cadmpeg_ir::assets::{Asset, AssetId};
        let mut losses = Vec::new();
        for (path, data) in &self.members {
            let key = cadmpeg_ir::ids::IdentityKey::encode_key_text(path);
            let asset = Asset::embed(
                ctx,
                "retain Onshape member",
                AssetId::mint(format!("onshape:document:asset#{key}"))
                    .map_err(|e| CodecError::malformed(e.to_string()))?,
                Some(path.as_str()).filter(|path| !path.trim().is_empty()),
                Some(if has_extension(path, "json") {
                    "application/json"
                } else if has_extension(path, "step") {
                    "application/step"
                } else {
                    "application/octet-stream"
                }),
                data.window(),
            )?;
            let Some(asset) = asset else {
                losses.push(
                    crate::loss::OnshapeLossCode::EmptyMember
                        .note(format!("empty bundle member {path:?}")),
                );
                continue;
            };
            ctx.charge_entities(1, "Onshape asset")?;
            ir.model.assets.push(asset);
        }
        Ok(losses)
    }
}
pub(crate) fn source_record(address: &str) -> cadmpeg_ir::ids::Identity {
    cadmpeg_ir::ids::Identity::compose(
        &cadmpeg_ir::identity_namespace!("onshape", "bundle", "source"),
        cadmpeg_ir::ids::IdentityKey::encode_key_text(address),
    )
}

pub(super) fn microversion(row: &Value, key: &str, expected: &str) -> Result<(), String> {
    if let Some(value) = row.get(key) {
        let actual = value
            .as_str()
            .or_else(|| value.get("theId").and_then(Value::as_str));
        if actual != Some(expected) {
            return Err(format!(
                "{key} does not match the pinned microversion; fetch a new bundle"
            ));
        }
    }
    Ok(())
}

pub(crate) fn external_entries(manifest: &Value) -> impl Iterator<Item = (&Value, &str)> {
    manifest
        .get("external")
        .and_then(Value::as_array)
        .filter(|rows| {
            rows.len() <= ROWS && manifest.get("external_format").and_then(Value::as_u64) == Some(1)
        })
        .into_iter()
        .flatten()
        .enumerate()
        .filter_map(|(index, row)| {
            let prefix = row.get("fetched")?.as_str()?;
            (prefix == format!("external/{index}")).then_some((row, prefix))
        })
}

fn coded(note: &LossNote) -> String {
    format!("{}: {}", note.code, note.message)
}

fn give_up_entry(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
    entry: &EntryRecord,
    (cause, why): (Cause, String),
    digest_only: bool,
    losses: &mut Vec<LossNote>,
    given_up: &mut Vec<GivenUpPart>,
) -> Result<(), CodecError> {
    let Some(view) = entry.evidence(root) else {
        losses.push(GivenUpRecord::new(source_record(&entry.name), cause, why).loss());
        return Ok(());
    };
    let mut part = Part::new(
        "onshape",
        ARCHIVE_ENTRY_PART,
        view,
        [ArenaClass::Model, ArenaClass::Design],
    )
    .named(entry.name.as_str());
    if digest_only {
        part = part.digest_only();
    }
    let id = part.id()?;
    if given_up.iter().any(|held| *held.id() == id) {
        losses.push(dropped_with(
            source_record(&entry.name),
            cadmpeg_ir::ids::Identity::from(id),
        ));
    } else {
        given_up.push(ctx.give_up_part(part, cause, cause.error(why))?);
    }
    Ok(())
}

pub(super) fn directory(root: View<'_>) -> Option<()> {
    ArchiveSnapshot::admit_directory(
        root,
        cadmpeg_core::decode::u64_from_index(MEMBERS),
        DIRECTORY_BYTES,
    )
}

fn admit_directory(root: View<'_>) -> Result<(), Error> {
    if directory(root).is_some() {
        return Ok(());
    }
    if ArchiveSnapshot::admit_directory(root, u64::MAX, u64::MAX).is_some() {
        return Err(over_limit("the ZIP directory exceeds the bundle limits"));
    }
    Err(failure("the ZIP directory cannot be read"))
}

pub(super) fn manifest(ctx: &DecodeContext<'_>, root: View<'_>) -> Result<Value, Error> {
    admit_directory(root)?;
    let snapshot = ArchiveSnapshot::with_repeated_names(ctx, root)?;
    let entry = snapshot
        .entry("manifest.json")
        .ok_or_else(|| failure("manifest.json is missing"))?;
    if entry.uncompressed_size > JSON_BYTES
        || !matches!(
            entry.compression,
            ZipCompression::Stored | ZipCompression::Deflate
        )
    {
        return Err(over_limit("manifest.json exceeds its admission limit"));
    }
    let view = snapshot.open(ctx, "manifest.json")?;
    let text =
        std::str::from_utf8(view.window()).map_err(|e| failure(format!("manifest.json: {e}")))?;
    Ok(ctx.parse_json_value(text, "Onshape manifest")?)
}

fn studio_prefix(folder: &str, manifest: &Value) -> Option<String> {
    let element = manifest
        .get("root_element")
        .or_else(|| manifest.pointer("/elements/0/id"))?
        .as_str()?;
    (!element.is_empty()
        && element
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-'))
    .then(|| format!("{folder}partstudios/{element}/"))
}

fn reference_manifest(name: &str) -> bool {
    let mut remaining = name;
    for _ in 0..MAX_REFERENCE_DEPTH {
        let Some(path) = remaining.strip_prefix("references/") else {
            return false;
        };
        let mut parts = path.splitn(4, '/');
        for _ in 0..3 {
            if !parts
                .next()
                .is_some_and(|id| id.len() == 24 && id.bytes().all(|b| b.is_ascii_hexdigit()))
            {
                return false;
            }
        }
        let Some(tail) = parts.next() else {
            return false;
        };
        if tail == "manifest.json" {
            return true;
        }
        remaining = tail;
    }
    false
}

fn has_extension(name: &str, suffix: &str) -> bool {
    name.rsplit_once('.')
        .is_some_and(|(_, extension)| extension == suffix)
}

fn schema_response(name: &str, prefix: &str) -> bool {
    let Some(member) = name.strip_prefix(prefix) else {
        return false;
    };
    if matches!(
        member,
        "features.json"
            | "bodydetails.json"
            | "featurescript.json"
            | "sketches.json"
            | "configuration.json"
            | "variables.json"
            | "bodydetails/index.json"
    ) {
        return true;
    }
    member
        .strip_prefix("bodydetails/")
        .and_then(|name| name.rsplit_once('.'))
        .is_some_and(|(ordinal, extension)| {
            extension == "json"
                && !ordinal.is_empty()
                && ordinal.bytes().all(|b| b.is_ascii_digit())
        })
}

fn variable_studio_response(name: &str) -> bool {
    let mut rest = name;
    while let Some(after_ref) = rest.strip_prefix("references/") {
        let mut parts = after_ref.splitn(4, '/');
        let ok = (0..3).all(|_| {
            parts
                .next()
                .is_some_and(|id| id.len() == 24 && id.bytes().all(|b| b.is_ascii_hexdigit()))
        });
        if !ok {
            return false;
        }
        let Some(tail) = parts.next() else {
            return false;
        };
        if tail == "variables.json" {
            return true;
        }
        rest = tail;
    }
    if let Some(after_ext) = rest.strip_prefix("external/") {
        if let Some((idx, tail)) = after_ext.split_once('/') {
            if !idx.is_empty() && idx.bytes().all(|b| b.is_ascii_digit()) {
                if tail == "variables.json" {
                    return true;
                }
                rest = tail;
            }
        }
    }
    let Some(tail) = rest.strip_prefix("variablestudios/") else {
        return false;
    };
    let Some((elem, file)) = tail.split_once('/') else {
        return false;
    };
    !elem.is_empty()
        && elem
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        && file == "variables.json"
}

#[cfg(test)]
mod tests;
