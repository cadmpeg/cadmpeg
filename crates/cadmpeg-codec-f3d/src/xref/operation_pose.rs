// SPDX-License-Identifier: Apache-2.0
//! Definition-local poses from direct operation-table paths (spec §1.4).

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{bounded_len, DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::products::Occurrence;
use cadmpeg_ir::transform::Transform;

use super::{
    decode_rigid_matrix, lp_ascii_strict, take_owned_reference, XrefReference, IDENTITY_ROWS,
};
use crate::layout::operation_table_header as header;
use crate::loss::F3dLossCode;
use crate::records::feature::assembly_features::DesignComponentOccurrence;

const ROOT_COMPONENT_TYPE_GUID: &str = "E03784ED-5E19-4E14-B9F2-3B07017018CD";
pub(crate) const TYPE_GUID: &str = "549FBB80-B890-473E-A5C0-415D3D9BF4E6";
const POSE_TRANSLATION_MM: f64 = 1.0e-4;
const POSE_ROTATION: f64 = 1.0e-9;

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct OperationPose {
    pub(super) matrix: [[f64; 4]; 4],
    pub(super) frame: Vec<u8>,
    pub(super) carrier: u64,
    source_root_record_index: u64,
    outer_record_index: Option<u64>,
    pub(super) path_record_indices: Vec<u64>,
    /// The path-ordinal value of a version-four table.
    pub(super) path_ordinal: Option<u32>,
    /// The type version of the table.
    pub(super) table_version: Option<u32>,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct DirectPose {
    pub(super) target_record_index: u64,
    pub(super) path_record_indices: Vec<u64>,
    pub(super) matrix: [[f64; 4]; 4],
    source_root_record_index: u64,
    outer_record_index: Option<u64>,
    pub(super) path_ordinal: Option<u32>,
}

#[derive(Debug, Clone, PartialEq)]
enum ParsedTable {
    Pose(DirectPose),
    Removed,
}

/// Grammar of an operation table between its name and its entry run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TableForm {
    /// A two-byte zero run and a one-reference path.
    ShortRun,
    /// A six-byte zero run and a one-reference path.
    LongRun,
    /// A six-byte zero run, a one- or two-reference path, and the path-ordinal field.
    PathOrdinals,
}

impl TableForm {
    const ALL: [Self; 3] = [Self::ShortRun, Self::LongRun, Self::PathOrdinals];

    fn of_version(version: u32) -> Option<Self> {
        match version {
            0 => Some(Self::ShortRun),
            1..=3 => Some(Self::LongRun),
            4 => Some(Self::PathOrdinals),
            _ => None,
        }
    }

    fn zero_run(self) -> usize {
        match self {
            Self::ShortRun => 2,
            Self::LongRun | Self::PathOrdinals => 6,
        }
    }
}

/// Marker byte of the path-ordinal field that follows an explicit occurrence path.
const PATH_ORDINAL_FIELD: u8 = 2;

pub(super) fn parse(body: &[u8]) -> Option<DirectPose> {
    match parse_table(body)? {
        ParsedTable::Pose(pose) => Some(pose),
        ParsedTable::Removed => None,
    }
}

fn parse_table(body: &[u8]) -> Option<ParsedTable> {
    let mut matches = TableForm::ALL
        .into_iter()
        .filter_map(|form| parse_form(body, form));
    let result = matches.next()?;
    matches.next().is_none().then_some(result)
}

pub(crate) fn direct_table_targets<'a>(
    tables: impl IntoIterator<Item = (u32, &'a [u8])>,
) -> std::collections::HashSet<u64> {
    tables
        .into_iter()
        .filter_map(|(version, body)| {
            let form = TableForm::of_version(version)?;
            parse(body).filter(|_| matches!(parse_form(body, form), Some(ParsedTable::Pose(_))))
        })
        .map(|pose| pose.target_record_index)
        .collect()
}

struct TableHeader {
    path_record_indices: Vec<u64>,
    path_ordinal: Option<u32>,
    source_root_record_index: u64,
    outer_record_index: Option<u64>,
    target: u64,
    next_offset: usize,
}

pub(crate) fn path_record_indices(body: &[u8]) -> Option<Vec<u32>> {
    parse_header(body, TableForm::PathOrdinals)?
        .path_record_indices
        .into_iter()
        .map(|index| u32::try_from(index).ok())
        .collect()
}

fn parse_header(body: &[u8], form: TableForm) -> Option<TableHeader> {
    let prefix = form.zero_run();
    class_tag(body)?;
    let (name, mut at) = lp_ascii_strict(body, header::LEN, 0..=body.len())?;
    if !name.is_ascii() {
        return None;
    }
    let end = at.checked_add(prefix)?;
    if body.get(at..end)?.iter().any(|b| *b != 0) {
        return None;
    }
    at = end;
    let deps = View::u32_le_at(body, at)?;
    at += 4;
    bounded_len(u64::from(deps), 1, body.len().checked_sub(at)?)?;
    for _ in 0..deps {
        take_owned_reference(body, &mut at)?;
    }
    let path_count = View::u32_le_at(body, at)?;
    if path_count == 0 {
        return None;
    }
    at += 4;
    bounded_len(u64::from(path_count), 11, body.len().checked_sub(at)?)?;
    let mut path_record_indices = Vec::with_capacity(usize::try_from(path_count).ok()?);
    for _ in 0..path_count {
        let (placement, inline) = take_owned_reference(body, &mut at)?.into_local()?;
        if placement == 0
            || inline.is_some_and(|guid| {
                !guid.eq_ignore_ascii_case(super::OCCURRENCE_PLACEMENT_TYPE_GUID)
            })
        {
            return None;
        }
        path_record_indices.push(placement);
    }
    let outer_record_index = (path_record_indices.len() >= 2).then(|| path_record_indices[0]);
    let target = *path_record_indices.last()?;
    let mut path_ordinal = None;
    if form == TableForm::PathOrdinals {
        if body.get(at) != Some(&PATH_ORDINAL_FIELD) || View::u32_le_at(body, at + 1)? != path_count
        {
            return None;
        }
        at += 5;
        bounded_len(u64::from(path_count), 4, body.len().checked_sub(at)?)?;
        for ordinal in 0..path_count {
            let value = View::u32_le_at(body, at)?;
            if ordinal == 0 {
                path_ordinal = Some(value);
            }
            at += 4;
        }
    }
    let (source_root_record_index, root_type) =
        take_owned_reference(body, &mut at)?.into_local()?;
    if source_root_record_index == 0
        || root_type.is_some_and(|guid| !guid.eq_ignore_ascii_case(ROOT_COMPONENT_TYPE_GUID))
    {
        return None;
    }
    Some(TableHeader {
        path_record_indices,
        path_ordinal,
        source_root_record_index,
        outer_record_index,
        target,
        next_offset: at,
    })
}

fn parse_form(body: &[u8], form: TableForm) -> Option<ParsedTable> {
    let TableHeader {
        path_record_indices,
        path_ordinal,
        source_root_record_index,
        outer_record_index,
        target,
        next_offset: mut at,
    } = parse_header(body, form)?;
    let cursor = View::u32_le_at(body, at)?;
    let count = View::u32_le_at(body, at + 4)?;
    if count == 0 || cursor != count - 1 {
        return None;
    }
    at += 8;
    bounded_len(u64::from(count), 14, body.len().checked_sub(at)?)?;
    let mut matrix = IDENTITY_ROWS;
    let mut removed = false;
    for _ in 0..count {
        let flags = body.get(at..at + 2)?;
        if !matches!(flags, [0 | 1, 0] | [1, 1]) {
            return None;
        }
        removed = flags == [1, 1];
        at += 2;
        take_owned_reference(body, &mut at)?.into_local()?;
        match body.get(at)? {
            1 => {
                matrix = IDENTITY_ROWS;
                at += 1;
            }
            0 => {
                matrix = decode_rigid_matrix(body, at + 1)?;
                at += 129;
            }
            _ => return None,
        }
    }
    if at != body.len() {
        return None;
    }
    Some(if removed {
        ParsedTable::Removed
    } else {
        ParsedTable::Pose(DirectPose {
            target_record_index: target,
            path_record_indices,
            matrix,
            source_root_record_index,
            outer_record_index,
            path_ordinal,
        })
    })
}

fn class_tag(body: &[u8]) -> Option<&str> {
    if View::u32_le_at(body, header::CLASS_TAG_LENGTH)? != header::CLASS_TAG_LENGTH_VALUE {
        return None;
    }
    let tag = body.get(header::CLASS_TAG..header::RECORD_INDEX)?;
    if !tag.iter().all(u8::is_ascii_digit) {
        return None;
    }
    std::str::from_utf8(tag).ok()
}

pub(super) fn carrier_index(body: &[u8]) -> Option<u64> {
    View::u64_le_at(body, header::RECORD_INDEX)
}

#[derive(Default)]
struct OperationTables {
    poses: BTreeMap<(String, Vec<u64>), Option<OperationPose>>,
    native: usize,
}

fn read(
    ctx: &DecodeContext<'_>,
    scan: &crate::container::ContainerScan<'_>,
) -> Result<OperationTables, CodecError> {
    let mut table = OperationTables::default();
    for entry in scan.entries.iter().filter(|entry| {
        scan.is_design_stream(entry, cadmpeg_core::container::ContainerRole::Bulkstream)
    }) {
        let Some(prefix) = entry.name.strip_suffix("BulkStream.dat") else {
            continue;
        };
        let meta_name = format!("{prefix}MetaStream.dat");
        if !scan.entries.iter().any(|entry| entry.name == meta_name) {
            continue;
        }
        let meta = scan.parsed_metastream(&meta_name)?;
        if !meta.types.iter().any(|entry| {
            entry.module == "Fusion" && entry.type_guid.as_str().eq_ignore_ascii_case(TYPE_GUID)
        }) {
            continue;
        }
        let mut types = BTreeMap::new();
        for (ordinal, ty) in meta.types.iter().enumerate().filter(|(_, ty)| {
            ty.module == "Fusion" && ty.type_guid.as_str().eq_ignore_ascii_case(TYPE_GUID)
        }) {
            for &entity in ty.entities.values() {
                types
                    .entry(entity)
                    .and_modify(|entry| {
                        if *entry != Some((ordinal, ty.version)) {
                            *entry = None;
                        }
                    })
                    .or_insert(Some((ordinal, ty.version)));
            }
        }
        let bytes = scan.entry_bytes(&entry.name)?;
        for record in crate::metastream::primary_record_frames(&meta, bytes.len())? {
            let Some(binding) = types.get(&record.entity_id) else {
                continue;
            };
            let Some((ordinal, version)) = binding else {
                table.native += 1;
                continue;
            };
            if TableForm::of_version(*version).is_none() {
                table.native += 1;
                continue;
            }
            let Some(body) = bytes.get(record.start..record.member_end) else {
                table.native += 1;
                continue;
            };
            let class = class_tag(body)
                .and_then(|tag| tag.parse::<usize>().ok())
                .and_then(|tag| tag.checked_sub(256));
            let identity = carrier_index(body);
            if class != Some(*ordinal) || identity != Some(record.entity_id) {
                table.native += 1;
                continue;
            }
            register(ctx, &mut table, &entry.name, body, Some(*version))?;
        }
    }
    Ok(table)
}

fn register(
    ctx: &DecodeContext<'_>,
    table: &mut OperationTables,
    stream: &str,
    body: &[u8],
    version: Option<u32>,
) -> Result<(), CodecError> {
    let parsed = version
        .and_then(TableForm::of_version)
        .and_then(|form| parse_table(body).filter(|_| parse_form(body, form).is_some()));
    let pose = match parsed {
        Some(ParsedTable::Pose(pose)) => pose,
        Some(ParsedTable::Removed) => return Ok(()),
        None => {
            table.native += 1;
            return Ok(());
        }
    };
    let carrier = carrier_index(body)
        .ok_or_else(|| CodecError::malformed("F3D operation table has no indexed identity"))?;
    let key = (
        crate::ids::native_scope(stream),
        pose.path_record_indices.clone(),
    );
    match table.poses.entry(key) {
        std::collections::btree_map::Entry::Vacant(entry) => {
            let mut frame = ctx.alloc_filled(body.len(), 0, "retain F3D operation-table pose")?;
            frame.copy_from_slice(body);
            entry.insert(Some(OperationPose {
                matrix: pose.matrix,
                frame,
                carrier,
                source_root_record_index: pose.source_root_record_index,
                outer_record_index: pose.outer_record_index,
                path_record_indices: pose.path_record_indices,
                path_ordinal: pose.path_ordinal,
                table_version: version,
            }));
        }
        std::collections::btree_map::Entry::Occupied(mut entry) => {
            table.native += 1 + usize::from(entry.get().is_some());
            entry.insert(None);
        }
    }
    Ok(())
}

pub(crate) fn collect(
    ctx: &DecodeContext<'_>,
    scan: &crate::container::ContainerScan<'_>,
    ir: &cadmpeg_ir::CadIr,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<BTreeMap<String, OperationPose>, CodecError> {
    type TargetPathEntry<'a> = (&'a [u64], Option<&'a OperationPose>);
    let mut result = BTreeMap::new();
    if ctx.container_only() {
        return Ok(result);
    }
    let mut matched = BTreeSet::new();
    let mut table = read(ctx, scan)?;
    if table.native != 0 {
        losses.push(F3dLossCode::OperationPoseNative.note(format!("{} operation table(s) have no unique admitted direct occurrence frame; they stay native", table.native)));
    }
    if table.poses.values().all(Option::is_none) {
        return Ok(result);
    }
    let Some(ns) = ir.native.namespace("f3d") else {
        losses.push(
            F3dLossCode::OperationPoseNative.note(
                "direct operation tables have no native occurrence namespace; they stay native",
            ),
        );
        return Ok(result);
    };
    let spaces = ns
        .arena_iter_as_for_decode::<crate::records::recipes::DesignComponentNamingSpace>(
            ctx,
            "design_component_naming_spaces",
        )
        .collect::<Result<Vec<_>, _>>()?;
    let roots = crate::design::decode::components::decode_local_components(scan, &spaces)?
        .into_iter()
        .filter_map(|(stream, components)| {
            components
                .root_component
                .filter(|root| components.roots.contains_key(root))
                .map(|root| (stream, root))
        })
        .collect();
    bind_source_roots(&mut table, &roots, losses);
    let mut by_target: BTreeMap<(String, u64), Vec<TargetPathEntry<'_>>> = BTreeMap::new();
    for ((stream, path), pose) in &table.poses {
        if let Some(&target) = path.last() {
            by_target
                .entry((stream.clone(), target))
                .or_default()
                .push((path.as_slice(), pose.as_ref()));
        }
    }
    let xrefs = ns
        .arena_iter_as_for_decode::<XrefReference>(ctx, "xref_references")
        .collect::<Result<Vec<_>, _>>()?;
    let locals = ns
        .arena_iter_as_for_decode::<DesignComponentOccurrence>(ctx, "design_component_occurrences")
        .collect::<Result<Vec<_>, _>>()?;
    let mut occ_records = BTreeMap::<&str, (&str, u64)>::new();
    for r in &xrefs {
        if let Some(source) = &r.placement_source {
            occ_records.insert(
                r.id.as_str(),
                (source.stream.as_str(), source.carrier_record_index),
            );
        }
    }
    for r in &locals {
        if let Some(stream) = crate::ids::native_stream(&r.id) {
            occ_records.insert(r.id.as_str(), (stream, u64::from(r.record_index)));
        }
    }
    let parents = crate::tree::parent_ids(&ir.model.product_definitions, &ir.model.occurrences);
    let occ_index: BTreeMap<&str, usize> = ir
        .model
        .occurrences
        .iter()
        .enumerate()
        .map(|(i, o)| (o.id.as_str(), i))
        .collect();
    let mut instance_paths: BTreeMap<&str, BTreeSet<Vec<u64>>> = BTreeMap::new();
    for o in &ir.model.occurrences {
        let Some(ref_id) = o.native_ref.as_ref().map(cadmpeg_ir::ids::Identity::as_str) else {
            continue;
        };
        let Some(&(stream, target)) = occ_records.get(ref_id) else {
            continue;
        };
        let mut chain = vec![target];
        let mut at = parents.get(&o.id);
        let mut steps = 0;
        while let Some(parent_id) = at {
            steps += 1;
            if steps > ir.model.occurrences.len() {
                break;
            }
            let Some(&parent_idx) = occ_index.get(parent_id.as_str()) else {
                break;
            };
            let Some(parent_ref) = ir.model.occurrences[parent_idx]
                .native_ref
                .as_ref()
                .map(cadmpeg_ir::ids::Identity::as_str)
            else {
                break;
            };
            let Some(&(parent_stream, parent_rec)) = occ_records.get(parent_ref) else {
                break;
            };
            if parent_stream != stream {
                break;
            }
            chain.push(parent_rec);
            at = parents.get(parent_id);
        }
        chain.reverse();
        instance_paths.entry(ref_id).or_default().insert(chain);
    }
    let select_pose = |id: &str, stream: &str, target: u64| -> Option<&OperationPose> {
        let entries = by_target.get(&(stream.to_owned(), target))?;
        if entries.len() == 1 {
            return entries[0].1;
        }
        let paths = instance_paths.get(id)?;
        if paths.is_empty() {
            return None;
        }
        let mut selected: Option<&OperationPose> = None;
        for chain in paths {
            let mut matched = entries.iter().filter(|(path, _)| *path == chain.as_slice());
            let Some((_, Some(pose))) = matched.next() else {
                return None;
            };
            if matched.next().is_some() {
                return None;
            }
            if let Some(prev) = selected {
                if prev.carrier != pose.carrier {
                    return None;
                }
            }
            selected = Some(pose);
        }
        selected
    };
    for r in xrefs {
        if let Some(source) = &r.placement_source {
            matched.insert((source.stream.clone(), source.carrier_record_index));
        }
        // Carriers of a nested design place their instance after the operation
        // tables, and yield to its table when they do not agree.
        let contained = r
            .contained_poses
            .iter()
            .any(|pose| !super::contained_pose_is_nested(pose));
        if r.current_pose.is_some() || contained || !r.owned_poses.is_empty() {
            if r.placement_source.as_ref().is_some_and(|s| {
                by_target.contains_key(&(s.stream.clone(), s.carrier_record_index))
            }) {
                losses.push(F3dLossCode::OperationPoseNative.note(format!("occurrence {}: component-path selectors take precedence over its operation table", r.id)));
            }
            continue;
        }
        if let Some(source) = r.placement_source {
            if let Some(pose) = select_pose(&r.id, &source.stream, source.carrier_record_index) {
                result.insert(r.id, pose.clone());
            }
        }
    }
    for r in locals {
        let Some(stream) = crate::ids::native_stream(&r.id) else {
            continue;
        };
        matched.insert((stream.to_owned(), u64::from(r.record_index)));
        if r.current_pose.is_some() {
            if by_target.contains_key(&(stream.to_owned(), u64::from(r.record_index))) {
                losses.push(F3dLossCode::OperationPoseNative.note(format!("occurrence {}: its local component-path selector takes precedence over its operation table", r.id)));
            }
            continue;
        }
        if let Some(pose) = select_pose(&r.id, stream, u64::from(r.record_index)) {
            result.insert(r.id, pose.clone());
        }
    }
    let mut reported_unmatched = BTreeSet::new();
    for ((stream, path), pose) in &table.poses {
        let Some(&target) = path.last() else {
            continue;
        };
        if pose.is_some()
            && !matched.contains(&(stream.clone(), target))
            && reported_unmatched.insert((stream.clone(), target))
        {
            losses.push(F3dLossCode::OperationPoseNative.note(format!("operation table for {stream} occurrence {target}: no native occurrence binds its path; it stays native")));
        }
    }
    Ok(result)
}

fn bind_source_roots(
    table: &mut OperationTables,
    roots: &BTreeMap<String, u64>,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) {
    for ((stream, path), pending) in &mut table.poses {
        let Some(pose) = pending else { continue };
        let target = path.last().copied().unwrap_or(0);
        if roots.get(stream).copied() != Some(pose.source_root_record_index) {
            losses.push(F3dLossCode::OperationPoseNative.note(format!("occurrence {target} in {stream}: the table's component reference does not bind the source root frame; the table stays native")));
            *pending = None;
        }
    }
}

pub(crate) fn reference_matches(reference: &XrefReference) -> bool {
    let Some(pose) = &reference.operation_pose else {
        return true;
    };
    reference
        .placement_source
        .as_ref()
        .is_some_and(|source| matches_pose(pose, source.carrier_record_index))
}

pub(crate) fn local_matches(occurrence: &DesignComponentOccurrence) -> bool {
    occurrence
        .operation_pose
        .as_ref()
        .is_none_or(|pose| matches_pose(pose, u64::from(occurrence.record_index)))
}

fn matches_pose(pose: &crate::records::xref::XrefOperationPose, target: u64) -> bool {
    parse(&pose.frame_bytes).is_some_and(|parsed| {
        parsed.target_record_index == target
            && carrier_index(&pose.frame_bytes) == Some(pose.carrier_record_index)
            && pose.transform.map_or(
                IDENTITY_ROWS,
                crate::records::xref::XrefPlacementTransform::rows,
            ) == parsed.matrix
    })
}

fn agree(a: Transform, b: Transform) -> bool {
    a.rows()
        .iter()
        .flatten()
        .zip(b.rows().iter().flatten())
        .enumerate()
        .all(|(i, (a, b))| {
            (a - b).abs()
                <= if i % 4 == 3 {
                    POSE_TRANSLATION_MM
                } else {
                    POSE_ROTATION
                }
        })
}

struct Placement<'a> {
    occurrences: &'a [Occurrence],
    index: BTreeMap<&'a str, usize>,
    /// The occurrence each nested occurrence sits in.
    parents: BTreeMap<cadmpeg_ir::ids::OccurrenceId, cadmpeg_ir::ids::OccurrenceId>,
    candidates: BTreeMap<usize, (Option<usize>, Transform)>,
    protected: &'a BTreeSet<cadmpeg_ir::ids::OccurrenceId>,
}

impl Placement<'_> {
    fn occurrence(&self, i: usize) -> Result<&Occurrence, CodecError> {
        self.occurrences
            .get(i)
            .ok_or_else(|| CodecError::malformed("F3D operation pose has no occurrence"))
    }

    fn parent(&self, i: usize) -> Result<Option<usize>, CodecError> {
        match self.parents.get(&self.occurrence(i)?.id) {
            Some(occurrence) => self
                .index
                .get(occurrence.as_str())
                .copied()
                .map(Some)
                .ok_or_else(|| CodecError::malformed("F3D operation pose has no owner")),
            None => Ok(None),
        }
    }

    fn world(&self, mut i: usize, mut baseline: bool) -> Result<Transform, CodecError> {
        let mut chain = Vec::new();
        loop {
            if chain.len() > self.occurrences.len() {
                return Err(CodecError::malformed("F3D operation pose owner cycle"));
            }
            let o = self.occurrence(i)?;
            baseline |= self.protected.contains(&o.id);
            let (parent, local) = if baseline {
                (self.parent(i)?, o.transform.unwrap_or_default())
            } else {
                self.candidates
                    .get(&i)
                    .copied()
                    .unwrap_or((self.parent(i)?, o.transform.unwrap_or_default()))
            };
            chain.push(local);
            let Some(parent) = parent else { break };
            i = parent;
        }
        compose_chain(chain)
    }

    fn candidate_world(&self, i: usize) -> Result<Transform, CodecError> {
        let (parent, local) = self.candidates.get(&i).copied().unwrap_or((
            self.parent(i)?,
            self.occurrence(i)?.transform.unwrap_or_default(),
        ));
        let parent = parent.map_or(Ok(Transform::identity()), |parent| {
            self.world(parent, false)
        })?;
        parent
            .compose(local)
            .map_err(|_| CodecError::malformed("F3D operation pose overflow"))
    }

    fn placed_world(&self, mut i: usize) -> Result<Transform, CodecError> {
        let mut chain = Vec::new();
        loop {
            if chain.len() > self.occurrences.len() {
                return Err(CodecError::malformed("F3D operation pose owner cycle"));
            }
            chain.push(if self.candidates.contains_key(&i) {
                self.local(i)?
            } else {
                self.occurrence(i)?.transform.unwrap_or_default()
            });
            let Some(parent) = self.parent(i)? else { break };
            i = parent;
        }
        compose_chain(chain)
    }

    fn local(&self, i: usize) -> Result<Transform, CodecError> {
        let parent = match self.parent(i)? {
            Some(j) => self.world(j, false)?,
            None => Transform::identity(),
        };
        let target = self.world(i, false)?;
        parent
            .try_inverse_affine()
            .and_then(|inverse| inverse.compose(target))
            .map_err(|_| CodecError::malformed("F3D operation pose inverse"))
    }
}

fn compose_chain(chain: Vec<Transform>) -> Result<Transform, CodecError> {
    chain
        .into_iter()
        .rev()
        .try_fold(Transform::identity(), |world, local| {
            world
                .compose(local)
                .map_err(|_| CodecError::malformed("F3D operation pose overflow"))
        })
}

pub(crate) fn project(
    ctx: &DecodeContext<'_>,
    ir: &mut cadmpeg_ir::CadIr,
    poses: &BTreeMap<String, OperationPose>,
    protected: &BTreeSet<cadmpeg_ir::ids::OccurrenceId>,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<usize, CodecError> {
    project_in_members(ctx, ir, poses, protected, losses, &BTreeMap::new())
}

/// [`project`] for a model that places archive member instances, whose
/// `instance_scopes` name the placement each member occurrence sits in.
pub(crate) fn project_in_members(
    ctx: &DecodeContext<'_>,
    ir: &mut cadmpeg_ir::CadIr,
    poses: &BTreeMap<String, OperationPose>,
    protected: &BTreeSet<cadmpeg_ir::ids::OccurrenceId>,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
    instance_scopes: &BTreeMap<cadmpeg_ir::ids::OccurrenceId, String>,
) -> Result<usize, CodecError> {
    if poses.is_empty() {
        return Ok(0);
    }
    let Some(ns) = ir.native.namespace("f3d") else {
        return Ok(0);
    };
    let mut streams = BTreeMap::new();
    let mut carriers = BTreeMap::new();
    for r in ns.arena_iter_as_for_decode::<XrefReference>(ctx, "xref_references") {
        let r = r?;
        if let Some(s) = r.placement_source {
            carriers.insert(r.id.clone(), s.carrier_record_index);
            streams.insert(r.id, s.stream);
        }
    }
    for r in ns
        .arena_iter_as_for_decode::<DesignComponentOccurrence>(ctx, "design_component_occurrences")
    {
        let r = r?;
        if let Some(s) = crate::ids::native_stream(&r.id) {
            carriers.insert(r.id.clone(), u64::from(r.record_index));
            streams.insert(r.id.clone(), s.to_owned());
        }
    }
    let parents = crate::tree::parent_ids_in_members(
        &ir.model.product_definitions,
        &ir.model.occurrences,
        instance_scopes,
    );
    let mut placement = Placement {
        occurrences: &ir.model.occurrences,
        parents,
        index: ir
            .model
            .occurrences
            .iter()
            .enumerate()
            .map(|(i, o)| (o.id.as_str(), i))
            .collect(),
        candidates: BTreeMap::new(),
        protected,
    };
    let mut groups = BTreeMap::<&str, Vec<usize>>::new();
    let mut unbound = BTreeSet::new();
    for (i, o) in placement.occurrences.iter().enumerate() {
        let Some(key) = o
            .native_ref
            .as_ref()
            .map(cadmpeg_ir::ids::Identity::as_str)
            .filter(|key| poses.contains_key(*key))
        else {
            continue;
        };
        let Some(stream) = streams.get(key) else {
            continue;
        };
        let Some(pose) = poses.get(key) else { continue };
        let mut boundary = None;
        if pose.path_record_indices.len() >= 2 {
            let expected = &pose.path_record_indices[..pose.path_record_indices.len() - 1];
            let mut matched_count = 0;
            let mut at = placement.parent(i)?;
            let mut seen = BTreeSet::new();
            let mut binds = false;
            while let Some(j) = at {
                if !seen.insert(j) {
                    return Err(CodecError::malformed("F3D operation pose owner cycle"));
                }
                let owner = placement.occurrence(j)?;
                let owner_ref = owner
                    .native_ref
                    .as_ref()
                    .map(cadmpeg_ir::ids::Identity::as_str);
                if owner_ref.and_then(|r| streams.get(r)) != Some(stream) {
                    break;
                }
                let Some(rec) = owner_ref.and_then(|r| carriers.get(r)).copied() else {
                    break;
                };
                let expected_rec = expected[expected.len() - 1 - matched_count];
                if rec != expected_rec {
                    break;
                }
                matched_count += 1;
                if matched_count == expected.len() {
                    boundary = Some(j);
                    binds = true;
                    break;
                }
                at = placement.parent(j)?;
            }
            if !binds {
                losses.push(F3dLossCode::OperationPoseNative.note(format!(
                    "occurrence {}: operation table outer placement is not an ancestor; the definition keeps its stored pose",
                    o.id
                )));
                unbound.insert(key);
                continue;
            }
        } else {
            let mut at = placement.parent(i)?;
            let mut seen = BTreeSet::new();
            while let Some(j) = at {
                if !seen.insert(j) {
                    return Err(CodecError::malformed("F3D operation pose owner cycle"));
                }
                let owner = placement.occurrence(j)?;
                if pose.outer_record_index.is_some_and(|outer| {
                    owner.native_ref.as_ref().is_some_and(|r| {
                        carriers.get(r.as_str()) == Some(&outer)
                            && streams.get(r.as_str()) == Some(stream)
                    })
                }) {
                    boundary = Some(j);
                    break;
                }
                if placement
                    .occurrence(j)?
                    .native_ref
                    .as_ref()
                    .and_then(|r| streams.get(r.as_str()))
                    .is_some_and(|s| s != stream)
                {
                    boundary = Some(j);
                    break;
                }
                at = placement.parent(j)?;
            }
            if let Some(outer) = pose.outer_record_index {
                let boundary_occurrence = boundary.map(|j| placement.occurrence(j)).transpose()?;
                let binds = boundary_occurrence
                    .and_then(|o| o.native_ref.as_ref())
                    .is_some_and(|r| {
                        carriers.get(r.as_str()) == Some(&outer)
                            && streams.get(r.as_str()) == Some(stream)
                    });
                if !binds {
                    losses.push(F3dLossCode::OperationPoseNative.note(format!(
                        "occurrence {}: operation table outer placement is not an ancestor; the definition keeps its stored pose",
                        o.id
                    )));
                    unbound.insert(key);
                    continue;
                }
            }
        }
        if unbound.contains(key) {
            continue;
        }
        groups.entry(key).or_default().push(i);
        placement.candidates.insert(
            i,
            (
                boundary,
                crate::design::components::neutral_transform(pose.matrix)?,
            ),
        );
    }
    for key in &unbound {
        if let Some(instances) = groups.remove(key) {
            for i in instances {
                placement.candidates.remove(&i);
            }
        }
    }
    let mut refused = BTreeSet::new();
    loop {
        let mut newly_refused = Vec::new();
        for (&key, instances) in &groups {
            if refused.contains(key) {
                continue;
            }
            let mut first = None;
            for &i in instances {
                let local = placement.local(i)?;
                let o = placement.occurrence(i)?;
                if (protected.contains(&o.id)
                    && !agree(placement.candidate_world(i)?, placement.world(i, true)?))
                    || first.is_some_and(|first| !agree(first, local))
                {
                    newly_refused.push(key);
                    break;
                }
                first = Some(local);
            }
        }
        for id in protected {
            let Some(&i) = placement.index.get(id.as_str()) else {
                continue;
            };
            if agree(placement.placed_world(i)?, placement.world(i, true)?) {
                continue;
            }
            let mut at = Some(i);
            let mut seen = BTreeSet::new();
            while let Some(j) = at {
                if !seen.insert(j) {
                    return Err(CodecError::malformed("F3D operation pose owner cycle"));
                }
                if placement.candidates.contains_key(&j) {
                    if let Some(key) = placement
                        .occurrence(j)?
                        .native_ref
                        .as_ref()
                        .map(cadmpeg_ir::ids::Identity::as_str)
                    {
                        if let Some((&key, _)) = groups.get_key_value(key) {
                            newly_refused.push(key);
                        }
                    }
                }
                at = placement.parent(j)?;
            }
        }
        if newly_refused.is_empty() {
            break;
        }
        for key in newly_refused {
            refused.insert(key);
            if let Some(instances) = groups.get(key) {
                for i in instances {
                    placement.candidates.remove(i);
                }
            }
        }
    }
    let mut placed = Vec::new();
    let mut applied = BTreeSet::new();
    for (&key, instances) in &groups {
        if refused.contains(key) {
            losses.push(F3dLossCode::OperationPoseDisagrees.note(format!("occurrence {key}: operation-table pose cannot preserve the component-path constraints for every instance; the definition keeps its stored pose")));
            continue;
        }
        let Some(&first) = instances.first() else {
            continue;
        };
        let local = placement.local(first)?;
        for &i in instances {
            placed.push((i, local));
        }
        applied.insert(key.to_owned());
    }
    for key in poses
        .keys()
        .filter(|key| !groups.contains_key(key.as_str()) && !unbound.contains(key.as_str()))
    {
        losses.push(F3dLossCode::OperationPoseNative.note(format!(
            "occurrence {key}: operation table names no projected occurrence; it stays native"
        )));
    }
    let count = placed
        .iter()
        .filter(|(i, transform)| {
            ir.model
                .occurrences
                .get(*i)
                .is_some_and(|o| !agree(*transform, o.transform.unwrap_or_default()))
        })
        .count();
    let identity = Transform::identity().rows();
    let mut left_identity = 0;
    for (i, transform) in placed {
        if let Some(o) = ir.model.occurrences.get_mut(i) {
            if super::is_document_definition(&o.prototype)
                && o.transform.unwrap_or_default().rows() == identity
                && transform.rows() != identity
            {
                left_identity += 1;
            }
            o.transform = Some(transform);
        }
    }
    crate::design::assembly::release_joint_placed(losses, left_identity);
    let ns = ir.native.namespace_mut(cadmpeg_ir::codec_id!("f3d"));
    for name in ["xref_references", "design_component_occurrences"] {
        if let Some(records) = ns.arenas_mut().get_mut(name) {
            for r in records {
                if !applied.contains(r.id()) {
                    continue;
                }
                let Some(pose) = poses.get(r.id()) else {
                    continue;
                };
                let operation = crate::records::xref::XrefOperationPose {
                    carrier_record_index: pose.carrier,
                    frame_bytes: pose.frame.clone().into(),
                    transform: Some(pose.matrix.try_into().map_err(CodecError::NotImplemented)?),
                };
                let mut fields = r.copy_fields(ctx)?;
                fields.insert(
                    "operation_pose".into(),
                    cadmpeg_core::serde_erase::to_json_value(&operation)
                        .map_err(|e| CodecError::malformed(e.to_string()))?,
                );
                *r = cadmpeg_ir::NativeRecord::new(
                    cadmpeg_ir::ids::Identity::new(r.id().to_owned())
                        .map_err(CodecError::malformed)?,
                    fields,
                )?;
            }
        }
    }
    let path_ordinals = applied
        .iter()
        .filter(|key| {
            poses
                .get(*key)
                .is_some_and(|pose| pose.path_ordinal.is_some())
        })
        .count();
    if path_ordinals != 0 {
        losses.push(F3dLossCode::OperationPosePathOrdinalAssumed.note(format!(
            "{path_ordinals} occurrence definition(s) take the pose of a version-four operation table; the path-ordinal value of the table is assumed to leave that pose unchanged (DR-1253)."
        )));
    }
    let assumed_versions = applied
        .iter()
        .filter(|key| {
            poses
                .get(*key)
                .is_some_and(|pose| matches!(pose.table_version, Some(2 | 3)))
        })
        .count();
    if assumed_versions != 0 {
        losses.push(F3dLossCode::OperationPoseVersionAssumed.note(format!(
            "{assumed_versions} occurrence definition(s) take the pose of a version-two or version-three operation table; these tables are assumed to carry the pose semantics of a version-one table (DR-1253)."
        )));
    }
    if !applied.is_empty() {
        losses.push(F3dLossCode::OperationPoseApplied.note(format!("{} occurrence definition(s) take their direct operation table's final pose in every instance; {count} instance transform(s) changed", applied.len())));
    }
    Ok(count)
}

#[cfg(test)]
mod tests;
