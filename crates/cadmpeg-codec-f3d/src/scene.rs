// SPDX-License-Identifier: Apache-2.0
//! Saved display transforms from complete local override rows.
//!
//! The exact counted name locates a candidate. Admission requires the following
//! 100+ bytes to close: pinned markers, a rigid matrix, the counted path class,
//! a checked pointer string and an even record-index run. This combined grammar
//! prevents a name inside another payload from becoming a transform row.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{u64_from_index, DecodeContext, ParseError, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::ids::OccurrenceId;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::products::Storage;
use cadmpeg_ir::report::loss::LossNote;

use crate::container::ContainerScan;
use crate::layout::{scene_override_prefix as prefix, scene_record_index as index_layout};
use crate::loss::named_records::NamedRecords;
use crate::loss::F3dLossCode;
use crate::tree::ExpandError;
use cadmpeg_f3d_native::records::scene::{
    valid_path_length, DisplayPose, SceneBinding, ScenePath, SceneTransform,
};

const NAME: &str = "OverrideTransformAttribute";
const COUNTED_NAME: &[u8] =
    b"\x1a\0\0\0O\0v\0e\0r\0r\0i\0d\0e\0T\0r\0a\0n\0s\0f\0o\0r\0m\0A\0t\0t\0r\0i\0b\0u\0t\0e\0";
const COUNTED_VISIBILITY: &[u8] =
    b"\x13\0\0\0V\0i\0s\0i\0b\0i\0l\0i\0t\0y\0A\0t\0t\0r\0i\0b\0u\0t\0e\0";
const COUNTED_OVERRIDE_VISIBILITY: &[u8] =
    b"\x26\0\0\0O\0v\0e\0r\0r\0i\0d\0e\0I\0n\0A\0c\0t\0i\0v\0a\0t\0e\0d\0V\0i\0s\0i\0b\0i\0l\0i\0t\0y\0A\0t\0t\0r\0i\0b\0u\0t\0e\0";
const PATH_CLASS: &str = "PersistentPassiveNodePath";
// resource-cap: MAX_STRING_UNITS = 2
const MAX_STRING_UNITS: u32 = 128;
const UNTAGGED_HIGH_WORD: u32 = 0;
const TAGGED_HIGH_WORD: u32 = 0x0100_0000;

pub(crate) type Sources = BTreeMap<String, [u64; 2]>;

#[derive(Debug)]
enum RowError {
    Read(ParseError),
    Grammar(&'static str),
    Decode(CodecError),
}

impl From<ParseError> for RowError {
    fn from(error: ParseError) -> Self {
        Self::Read(error)
    }
}
impl From<CodecError> for RowError {
    fn from(error: CodecError) -> Self {
        Self::Decode(error)
    }
}
impl std::fmt::Display for RowError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Read(error) => write!(f, "{error:?}"),
            Self::Grammar(message) => f.write_str(message),
            Self::Decode(error) => error.fmt(f),
        }
    }
}

fn text<'a>(
    view: &mut View<'a>,
) -> Result<cadmpeg_f3d_native::bytes::utf16::Utf16View<'a>, RowError> {
    let count = view.req_u32_le()?;
    if count > MAX_STRING_UNITS {
        return Err(RowError::Grammar(
            "scene string exceeds its code-unit bound",
        ));
    }
    let bytes = view
        .counted(u64::from(count), 2)
        .ok_or(RowError::Grammar("UTF-16 count exceeds the stream"))?
        .get();
    let raw = view.req_take(
        bytes
            .checked_mul(2)
            .ok_or(RowError::Grammar("UTF-16 length overflow"))?,
    )?;
    cadmpeg_f3d_native::bytes::utf16::Utf16View::new(raw)
        .ok_or(RowError::Grammar("invalid UTF-16 text"))
}

fn row(
    ctx: &DecodeContext<'_>,
    mut view: View<'_>,
    stream: &str,
    offset: u64,
) -> Result<DisplayPose, RowError> {
    let mut fixed = view.req_take_child(prefix::LEN)?;
    if !text(&mut fixed)?.eq_str(NAME)
        || fixed.req_take(prefix::PROLOGUE_VALUE.len())? != prefix::PROLOGUE_VALUE
    {
        return Err(RowError::Grammar("override name or prologue mismatch"));
    }
    let mut matrix = [[0.0; 4]; 4];
    for column in 0..4 {
        for matrix_row in &mut matrix {
            matrix_row[column] = f64::from(fixed.req_f32_le()?);
        }
    }
    SceneTransform::try_from(matrix).map_err(RowError::Grammar)?;
    for matrix_row in &mut matrix[..3] {
        matrix_row[3] *= crate::design::parameters::DESIGN_LENGTH_TO_MILLIMETRE;
    }
    let transform = SceneTransform(matrix);
    if fixed.req_take(prefix::PATH_MARKERS_VALUE.len())? != prefix::PATH_MARKERS_VALUE
        || !text(&mut fixed)?.eq_str(PATH_CLASS)
    {
        return Err(RowError::Grammar("override path marker or class mismatch"));
    }
    let pointer = text(&mut view)?;
    let plain = !pointer.is_empty() && pointer.chars().all(|ch| ch.is_ascii_hexdigit());
    let prefixed = pointer.len() > 2
        && pointer.chars().take(2).eq("0x".chars())
        && pointer.chars().skip(2).all(|ch| ch.is_ascii_hexdigit());
    if !plain && !prefixed {
        return Err(RowError::Grammar(
            "override pointer requires hexadecimal text",
        ));
    }
    let count = view.req_u32_le()?;
    let count = view
        .counted(u64::from(count), index_layout::LEN)
        .ok_or(RowError::Grammar("override path exceeds the stream"))?
        .get();
    if !valid_path_length(count) {
        return Err(RowError::Grammar(
            "override path requires a bounded even count",
        ));
    }
    let mut path = ctx.alloc_filled(count, 0_u64, "F3D scene path")?;
    let mut tagged_from = None;
    for (position, index) in path.iter_mut().enumerate() {
        let high = view.req_u32_be()?;
        let middle = view.req_u32_be()?;
        let low = view.req_u32_be()?;
        match high {
            UNTAGGED_HIGH_WORD if tagged_from.is_none() => {}
            TAGGED_HIGH_WORD if tagged_from.is_some() => {}
            TAGGED_HIGH_WORD if position.is_multiple_of(2) => {
                tagged_from = Some(u64_from_index(position));
            }
            _ => {
                return Err(RowError::Grammar(
                    "override element requires a record index in an untagged path, tagged path, or tagged pair suffix",
                ));
            }
        }
        *index = (u64::from(middle) << 32) | u64::from(low);
    }
    Ok(DisplayPose {
        id: cadmpeg_f3d_native::ids::native_scoped_id(stream, "display-pose", offset),
        stream: stream.to_owned(),
        byte_offset: offset,
        path: ScenePath(path),
        tagged_from,
        transform,
        binding: SceneBinding::Unbound {},
    })
}

static COUNTED_NAME_FINDER: std::sync::LazyLock<memchr::memmem::Finder<'static>> =
    std::sync::LazyLock::new(|| memchr::memmem::Finder::new(COUNTED_NAME));
static COUNTED_VISIBILITY_FINDER: std::sync::LazyLock<memchr::memmem::Finder<'static>> =
    std::sync::LazyLock::new(|| memchr::memmem::Finder::new(COUNTED_VISIBILITY));
static COUNTED_OVERRIDE_VISIBILITY_FINDER: std::sync::LazyLock<memchr::memmem::Finder<'static>> =
    std::sync::LazyLock::new(|| memchr::memmem::Finder::new(COUNTED_OVERRIDE_VISIBILITY));

fn read(
    ctx: &DecodeContext<'_>,
    view: View<'_>,
    stream: &str,
    losses: &mut Vec<LossNote>,
) -> Result<Vec<DisplayPose>, CodecError> {
    let mut rows = Vec::new();
    let mut refused = 0_u64;
    let mut first = None;
    for relative in COUNTED_NAME_FINDER.find_iter(view.window()) {
        let offset = view
            .start()
            .checked_add(relative)
            .ok_or_else(|| CodecError::malformed("scene offset overflow"))?;
        let candidate = view
            .child(offset, view.end())
            .ok_or_else(|| CodecError::malformed("scene candidate exceeds its stream"))?;
        match row(ctx, candidate, stream, u64_from_index(relative)) {
            Ok(record) => {
                ctx.charge_entities(1, "F3D display pose")?;
                rows.push(record);
            }
            Err(RowError::Decode(error)) => return Err(error),
            Err(error) => {
                refused = refused
                    .checked_add(1)
                    .ok_or_else(|| CodecError::malformed("scene refusal count overflow"))?;
                first.get_or_insert_with(|| format!("at byte {relative}: {error}"));
            }
        }
    }
    if refused > 0 {
        losses.push(F3dLossCode::SceneOverrideRefused.note(format!(
            "{stream}: {refused} display override candidate(s) refused; first: {}",
            first.unwrap_or_default()
        )));
    }
    let native_names = COUNTED_VISIBILITY_FINDER
        .find_iter(view.window())
        .count()
        .checked_add(
            COUNTED_OVERRIDE_VISIBILITY_FINDER
                .find_iter(view.window())
                .count(),
        )
        .ok_or_else(|| CodecError::malformed("scene visibility count overflow"))?;
    if native_names != 0 {
        losses.push(F3dLossCode::SceneVisibilityNative.note(format!(
            "{stream}: {native_names} saved scene visibility name(s) remain in the native source image with unresolved node framing and instance bindings (DR-252)."
        )));
    }
    Ok(rows)
}

pub(crate) fn collect(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    scan: &ContainerScan<'_>,
    ir: &mut cadmpeg_ir::CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<bool, CodecError> {
    if ctx.container_only() {
        return Ok(false);
    }
    let mut rows = Vec::new();
    if let Some(folder) = scan.design_asset_folder() {
        let stream = format!("{folder}/OGS.BlobFolder/OGS/DefaultScene/world");
        if let Some(view) = scan.entry_view(&stream) {
            rows = read(ctx, view, &stream, losses)?;
        }
    }
    let present = !rows.is_empty();
    ir.native
        .own_mut(token)
        .set_arena(ctx, "display_poses", &rows)?;
    Ok(present)
}

pub(crate) fn sources(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    scan: &ContainerScan<'_>,
    ir: &cadmpeg_ir::CadIr,
) -> Result<Sources, CodecError> {
    let Some(native) = ir.native.own(token) else {
        return Ok(Sources::new());
    };
    let spaces = cadmpeg_f3d_native::native::load_design_component_naming_spaces(ctx, native)?;
    let components = crate::design::decode::components::decode_local_components(scan, &spaces)?;
    let mut owners = BTreeMap::<&str, BTreeMap<u64, Option<u64>>>::new();
    for (stream, components) in &components {
        let index = owners.entry(stream).or_default();
        for (record, definition) in &components.roots {
            cadmpeg_core::decode::insert_unique(index, definition.root_entity, *record);
        }
    }
    let owner = |stream: &str, entity| owners.get(stream)?.get(&entity).copied().flatten();
    let mut out = Sources::new();
    for carrier in cadmpeg_f3d_native::native::iter_component_occurrences(ctx, native) {
        let carrier = carrier?;
        if let Some(definition) = cadmpeg_f3d_native::ids::native_stream(&carrier.id)
            .and_then(|stream| owner(stream, carrier.owner_entity))
        {
            out.insert(carrier.id, [definition, u64::from(carrier.record_index)]);
        }
    }
    for reference in cadmpeg_f3d_native::native::iter_xref_references(ctx, native) {
        let reference = reference?;
        if let Some(source) = &reference.placement_source {
            if let Some(definition) = source
                .owner
                .as_ref()
                .and_then(|entity| owner(&source.stream, entity.target))
            {
                out.insert(reference.id, [definition, source.carrier_record_index]);
            }
        }
    }
    Ok(out)
}

pub(crate) fn bind(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    ir: &mut cadmpeg_ir::CadIr,
    sources: &Sources,
    instance_scopes: &BTreeMap<OccurrenceId, String>,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let Some(native) = ir.native.own(token) else {
        return Ok(());
    };
    let mut rows: Vec<DisplayPose> = cadmpeg_f3d_native::native::load_display_poses(ctx, native)?;
    if rows.is_empty() {
        return Ok(());
    }
    let expanded = match crate::tree::expand(
        &ctx.policy().limits,
        &ir.model.product_definitions,
        &ir.model.occurrences,
        instance_scopes,
    ) {
        Ok(expanded) => expanded,
        Err(refusal) => {
            let (code, reason) = match refusal {
                ExpandError::Codec(error) => return Err(error),
                ExpandError::Cycle => (
                    F3dLossCode::LocalOccurrenceOwnerCycle,
                    "malformed container: the F3D instance tree contains a cycle",
                ),
                ExpandError::EntityLimit => (
                    F3dLossCode::LocalOccurrenceExpansionLimit,
                    "the expanded F3D instance tree exceeds the entity limit",
                ),
            };
            losses.push(code.note(format!(
                "instance tree could not be expanded for display poses ({reason}); using unexpanded tree"
            )));
            crate::tree::Expanded {
                definitions: ir.model.product_definitions.clone(),
                parents: crate::tree::parent_ids(
                    &ir.model.product_definitions,
                    &ir.model.occurrences,
                ),
                occurrences: ir.model.occurrences.clone(),
                occurrence_of: ir
                    .model
                    .occurrences
                    .iter()
                    .map(|record| (record.id.clone(), record.id.clone()))
                    .collect(),
            }
        }
    };
    let occurrences = expanded
        .occurrences
        .iter()
        .map(|record| (record.id.as_str(), record))
        .collect::<BTreeMap<_, _>>();
    let parents = &expanded.parents;
    let unread_definitions = expanded
        .definitions
        .iter()
        .filter(|definition| matches!(definition.storage, Storage::External(_)))
        .map(|definition| definition.id.as_str())
        .collect::<BTreeSet<_>>();
    let mut unread_paths = BTreeSet::<Vec<u64>>::new();
    let mut paths = BTreeMap::<Vec<u64>, Option<OccurrenceId>>::new();
    for occurrence in &expanded.occurrences {
        let Some(target) = expanded.occurrence_of.get(&occurrence.id) else {
            continue;
        };
        if !occurrence
            .native_ref
            .as_ref()
            .is_some_and(|reference| sources.contains_key(reference.as_str()))
        {
            continue;
        }
        let mut chain = Vec::new();
        let mut seen = BTreeSet::new();
        let mut current = Some(occurrence);
        let mut valid = true;
        while let Some(record) = current {
            if !seen.insert(record.id.as_str()) {
                valid = false;
                break;
            }
            if let Some(reference) = &record.native_ref {
                if let Some(pair) = sources.get(reference.as_str()) {
                    chain.push(*pair);
                } else {
                    valid = false;
                    break;
                }
            }
            current = match parents.get(&record.id) {
                None => None,
                Some(parent) => {
                    let parent = occurrences.get(parent.as_str()).copied();
                    if parent.is_none() {
                        valid = false;
                    }
                    parent
                }
            };
        }
        if valid && !chain.is_empty() {
            let path = chain.into_iter().rev().flatten().collect::<Vec<_>>();
            if unread_definitions.contains(occurrence.prototype.as_str()) {
                unread_paths.insert(path.clone());
            }
            cadmpeg_core::decode::insert_unique_with(&mut paths, path, || Some(target.clone()));
        }
    }
    let mut unbound = NamedRecords::default();
    let mut unread = NamedRecords::default();
    let mut ambiguous = NamedRecords::default();
    for record in &mut rows {
        if record.tagged_from.is_some_and(|first| first != 0) {
            unbound.push(&record.id);
            record.binding = SceneBinding::Unbound {};
            continue;
        }
        record.binding = match paths.get(&record.path.0) {
            Some(Some(occurrence)) => SceneBinding::Bound {
                occurrence: occurrence.clone(),
            },
            Some(None) => {
                ambiguous.push(&record.id);
                SceneBinding::Ambiguous {}
            }
            None => {
                if continues_unread(&record.path.0, &paths, &unread_paths) {
                    unread.push(&record.id);
                } else {
                    unbound.push(&record.id);
                }
                SceneBinding::Unbound {}
            }
        };
    }
    if !unbound.is_empty() {
        losses.push(F3dLossCode::SceneOverrideUnbound.note_records(
            &unbound,
            "display override row(s) have no neutral occurrence at their alternating record-index path.",
        ));
    }
    if !unread.is_empty() {
        losses.push(F3dLossCode::SceneOverrideDocumentUnread.note_records(
            &unread,
            "display override row(s) belong to an external document that was not read.",
        ));
    }
    if !ambiguous.is_empty() {
        losses.push(F3dLossCode::SceneOverrideAmbiguous.note_records(
            &ambiguous,
            "display override row(s) share their alternating record-index path with multiple neutral occurrences.",
        ));
    }
    ir.native
        .own_mut(token)
        .set_arena(ctx, "display_poses", &rows)?;
    Ok(())
}

fn continues_unread(
    path: &[u64],
    paths: &BTreeMap<Vec<u64>, Option<OccurrenceId>>,
    unread_paths: &BTreeSet<Vec<u64>>,
) -> bool {
    (1..path.len() / 2)
        .rev()
        .find_map(|pairs| paths.get_key_value(&path[..pairs.checked_mul(2)?]))
        .is_some_and(|(prefix, occurrence)| occurrence.is_some() && unread_paths.contains(prefix))
}

pub(crate) fn validate(
    rows: &[DisplayPose],
    model: &cadmpeg_ir::document::Model,
) -> Vec<cadmpeg_ir::report::check::Finding> {
    let occurrences = model
        .occurrences
        .iter()
        .map(|record| &record.id)
        .collect::<BTreeSet<_>>();
    rows.iter()
        .filter_map(|row| {
            let tagged_valid = row.tagged_from.is_none_or(|first| {
                first.is_multiple_of(2) && first < u64_from_index(row.path.0.len())
            });
            let message = if !tagged_valid {
                "Fusion displayed pose has an invalid tagged path suffix"
            } else if let SceneBinding::Bound { occurrence } = &row.binding {
                if row.tagged_from.is_some_and(|first| first != 0) {
                    "Fusion displayed pose binds a tagged path"
                } else if occurrences.contains(occurrence) {
                    return None;
                } else {
                    "Fusion displayed pose binds a missing occurrence"
                }
            } else {
                return None;
            };
            Some(cadmpeg_ir::report::check::Finding {
                entity: Some(row.id.clone()),
                ..cadmpeg_ir::report::check::Finding::new(
                    cadmpeg_ir::report::check::Check::NativeLinks,
                    cadmpeg_ir::rule_name!("f3d/scene.displayed-pose-binding"),
                    cadmpeg_ir::report::Severity::Error,
                    message.to_owned(),
                )
            })
        })
        .collect()
}

#[cfg(test)]
mod tests;
