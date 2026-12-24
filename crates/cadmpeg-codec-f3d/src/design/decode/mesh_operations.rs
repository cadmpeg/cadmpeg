// SPDX-License-Identifier: Apache-2.0

use super::mesh;
use super::meta::{dynamic_type, record_header_class_tag};
use crate::bytes::take_reference;
use crate::container::ContainerScan;
use crate::layout::indexed_design_record_header as header;
use crate::layout::mesh_operation_group_prefix as group;
use crate::layout::mesh_operation_scope_prefix as prefix;
use crate::layout::paramesh_operation_member_prefix as member;
use crate::records::feature::mesh_operation::{
    DesignMeshOperation, DesignMeshSettings, PLANE_CUT_KIND,
};
use crate::records::feature::mesh_sources::DesignMeshSource;
use crate::records::feature::mesh_tessellation::{
    DesignMeshTessellation, DesignMeshTessellationOperand,
};
use crate::records::feature::scope::DesignParameterScope;
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use std::collections::{HashMap, HashSet};

pub(crate) fn scope_bytes<'a>(
    scan: &ContainerScan<'a>,
    scope: &DesignParameterScope,
) -> Option<(String, View<'a>)> {
    let stream = crate::ids::native_stream(&scope.id)?.strip_prefix("f3d:")?;
    let entry = crate::ids::decode_identity_key_component(stream)?;
    let bytes = scan.entry_view(&entry)?;
    Some((entry, bytes))
}

/// Native evidence for the mesh operations of the timeline.
#[derive(Default)]
pub(crate) struct Read {
    pub(crate) tessellations: Vec<(String, DesignMeshTessellation)>,
    pub(crate) operations: Vec<(String, DesignMeshOperation)>,
    pub(crate) sources: Vec<(String, Vec<DesignMeshSource>)>,
    pub(crate) losses: Vec<cadmpeg_ir::report::loss::LossNote>,
}

impl Read {
    fn omitted(&mut self, scope: &DesignParameterScope, fields: &[&str]) {
        if !fields.is_empty() {
            self.losses.push(
                crate::loss::F3dLossCode::FeatureNativeValueOmitted.note(format!(
                    "scope {}: the design and native records do not state {}.",
                    scope.id,
                    fields.join(", ")
                )),
            );
        }
    }
}

/// Read mesh tessellation and source records once per Design stream.
pub(crate) fn read(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan<'_>,
    scopes: &[DesignParameterScope],
    timeline_scopes: &HashSet<String>,
) -> Result<Read, CodecError> {
    let mut streams = HashMap::<String, Option<MeshOperationRecords<'_>>>::new();
    let mut out = Read::default();
    for scope in scopes
        .iter()
        .filter(|scope| timeline_scopes.contains(&scope.id))
    {
        let kind = scope.kind_name();
        if !matches!(
            kind,
            "MeshTessellate"
                | "Convert Mesh"
                | "MeshSeparate"
                | PLANE_CUT_KIND
                | combine::SOURCE_KIND
                | FACE_GROUPS_KIND
        ) && MeshOperationKind::from_name(kind).is_none()
        {
            continue;
        }
        let Some((entry, bytes)) = scope_bytes(scan, scope) else {
            continue;
        };
        let indexed = match streams.entry(entry) {
            std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::hash_map::Entry::Vacant(entry) => {
                let meta = match crate::design::decode::meta::metadata_for_bulk_stream(
                    scan,
                    entry.key(),
                ) {
                    Ok(meta) => meta,
                    Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
                    Err(_) => None,
                };
                entry.insert(meta.map(|meta| MeshOperationRecords::index(bytes, meta)))
            }
        };
        let Some(records) = indexed.as_ref() else {
            continue;
        };
        let source = |wrapper, group: Option<u32>| -> Result<DesignMeshSource, CodecError> {
            let Some(group) = group else {
                return Ok(DesignMeshSource {
                    wrapper,
                    ..Default::default()
                });
            };
            let held = records.group_body_references(ctx, group)?;
            Ok(DesignMeshSource {
                wrapper,
                group: Some(group),
                declared_count: held.declared_count,
                members: held.member_references,
                bodies: held.references,
                selections: held.selections,
                complete: held.framing.is_none(),
            })
        };
        if kind == FACE_GROUPS_KIND {
            for member in scope.reference_members().values() {
                let held = source(None, Some(*member))?;
                if held.declared_count.is_some() {
                    out.sources.push((scope.id.clone(), vec![held]));
                    break;
                }
            }
            continue;
        }
        if kind == combine::SOURCE_KIND {
            let Ok(parsed) = records.combine_scope(ctx, scope.record_index)? else {
                continue;
            };
            if let Some((groups, operation)) = parsed.operation() {
                let sources = groups
                    .into_iter()
                    .map(|group| source(None, group))
                    .collect::<Result<Vec<_>, _>>()?;
                out.sources.push((scope.id.clone(), sources));
                out.operations.push((scope.id.clone(), operation));
                continue;
            }
            let mut omitted = Vec::new();
            if parsed.flag.is_some() {
                omitted.push("the combine scope flag");
            }
            if parsed.prefix.iter().any(|byte| *byte != 0) {
                omitted.push("the nonstandard combine prefix");
            }
            if parsed.control.is_some() {
                omitted.push("the combine control");
            }
            if parsed.extra_word.is_some()
                || parsed.raw_byte.is_some()
                || parsed.tail_word.is_some()
            {
                omitted.push("the combine auxiliary controls");
            }
            if parsed.tool_count.is_some() || !parsed.tools.is_empty() {
                omitted.push("the combine tool count or reference slots");
            }
            if parsed.target.is_some() {
                omitted.push("the combine target reference slot");
            }
            if parsed.input_geometry.is_some() || parsed.output_geometry.is_some() {
                omitted.push("the combine geometry reference slots");
            }
            if parsed.prefix_word.is_some() {
                omitted.push("the combine prefix word");
            }
            let (mut member_facts, mut body_facts) = (false, false);
            for reference in parsed.target.iter().chain(&parsed.tools) {
                let group = match *reference {
                    MeshReference::Local(group) => Some(group),
                    MeshReference::TypedLocal {
                        target,
                        inline_type,
                    } if inline_type.eq_ignore_ascii_case(mesh::MESH_OPERATION_GROUP_TYPE_GUID) => {
                        Some(target)
                    }
                    _ => None,
                };
                if let Some(group) = group {
                    let captured = records.group_body_references(ctx, group)?;
                    member_facts |= captured.declared_count.is_some()
                        || captured.member_references.iter().any(|member| *member != 0);
                    body_facts |= captured.references.iter().any(|body| *body != 0);
                }
            }
            if member_facts {
                omitted.push("the combine group membership");
            }
            if body_facts {
                omitted.push("the combine group body references");
            }
            out.omitted(scope, &omitted);
            continue;
        }
        if kind == PLANE_CUT_KIND {
            let Ok(parsed) = records.plane_cut_scope(scope.record_index) else {
                continue;
            };
            if let Some((group, operation)) = parsed.operation() {
                out.sources
                    .push((scope.id.clone(), vec![source(None, Some(group))?]));
                out.operations.push((scope.id.clone(), operation));
                continue;
            }
            let mut omitted = Vec::new();
            if !parsed.prefix.is_empty() {
                omitted.push("the plane-cut prefix bytes");
            }
            if parsed.flag.is_some() {
                omitted.push("the plane-cut scope flag");
            }
            if parsed.mode.is_some() {
                omitted.push("the plane-cut mode");
            }
            if parsed.matrix_count.is_some() {
                omitted.push("the plane-cut matrix count");
            }
            if parsed.matrix.iter().any(Option::is_some) {
                omitted.push("the plane-cut matrix values");
            }
            if parsed.fill.is_some() {
                omitted.push("the plane-cut fill selector");
            }
            if parsed.side.is_some() {
                omitted.push("the plane-cut retained-side selector");
            }
            if parsed.references.iter().any(Option::is_some) {
                omitted.push("the plane-cut reference slots");
            }
            if parsed.prefix_word.is_some()
                || parsed.tail_word.is_some()
                || parsed.tail_byte.is_some()
            {
                omitted.push("the plane-cut auxiliary controls");
            }
            let (mut member_facts, mut body_facts) = (false, false);
            for reference in parsed.references[..2].iter().flatten() {
                let group = match *reference {
                    MeshReference::Local(group) => Some(group),
                    MeshReference::TypedLocal {
                        target,
                        inline_type,
                    } if inline_type.eq_ignore_ascii_case(mesh::MESH_OPERATION_GROUP_TYPE_GUID) => {
                        Some(target)
                    }
                    _ => None,
                };
                if let Some(group) = group {
                    let captured = records.group_body_references(ctx, group)?;
                    member_facts |= captured.declared_count.is_some()
                        || captured.member_references.iter().any(|member| *member != 0);
                    body_facts |= captured.references.iter().any(|body| *body != 0);
                }
            }
            if member_facts {
                omitted.push("the plane-cut group membership");
            }
            if body_facts {
                omitted.push("the plane-cut group body references");
            }
            out.omitted(scope, &omitted);
            continue;
        }
        if kind == "MeshSeparate" {
            let Ok(parsed) = records.separate_scope(ctx, scope.record_index)? else {
                continue;
            };
            if let Some((group, operation)) = parsed.operation() {
                out.sources
                    .push((scope.id.clone(), vec![source(None, Some(group))?]));
                out.operations.push((scope.id.clone(), operation));
                out.omitted(
                    scope,
                    &[
                        "the separated body references",
                        "the separation source auxiliary fields",
                    ],
                );
                continue;
            }
            let mut omitted = Vec::new();
            if !parsed.frame.window().is_empty() {
                omitted.push("the separation scope bytes");
            }
            if let Some(group) = parsed.source.and_then(separate::Slot::admitted) {
                if let Ok(source) = records.separate_source(ctx, group)? {
                    if !source.group.frame.window().is_empty() {
                        omitted.push("the separation source group bytes");
                    }
                    if source.members.iter().any(|member| {
                        member
                            .as_ref()
                            .and_then(|entry| entry.as_ref().ok())
                            .is_some_and(|member| !member.frame.window().is_empty())
                    }) {
                        omitted.push("the separation source member bytes");
                    }
                }
            }
            out.omitted(scope, &omitted);
            continue;
        }
        if kind == "MeshTessellate" {
            let Ok(parsed) = records.tessellate_scope(ctx, scope.record_index)? else {
                continue;
            };
            let mut deviations = parsed.deviations;
            let mut operands = ctx.alloc_filled(
                parsed.operands.len(),
                None,
                "retain F3D tessellation operands",
            )?;
            for (ordinal, operand) in parsed.operands.into_iter().enumerate() {
                let Some(record_index) = operand else {
                    continue;
                };
                let mut held = DesignMeshTessellationOperand {
                    record_index,
                    group: None,
                    body: None,
                };
                if let Ok(read) = records.tessellate_operand(record_index) {
                    held.group = Some(read.group);
                    held.body = Some(read.body);
                    deviations.extend(read.deviations);
                }
                operands[ordinal] = Some(held);
            }
            out.tessellations.push((
                scope.id.clone(),
                DesignMeshTessellation {
                    owners: parsed.owners,
                    operand_count: parsed.operand_count,
                    operands,
                    quads: parsed.quads,
                    refinement: parsed.refinement,
                    deviations: deviations
                        .into_iter()
                        .map(|(field, value)| (field.to_owned(), value))
                        .collect(),
                },
            ));
            continue;
        }
        if let Some(operation) = MeshOperationKind::from_name(kind) {
            let Ok(frame) = records.validate_scope(operation, scope.record_index) else {
                continue;
            };
            let Ok(parsed) = read_scope(operation, frame.window()) else {
                continue;
            };
            if let Some(settings) = stated_settings(parsed.fields) {
                let group = (parsed.source_group != 0).then_some(parsed.source_group);
                out.sources
                    .push((scope.id.clone(), vec![source(None, group)?]));
                out.operations.push((
                    scope.id.clone(),
                    DesignMeshOperation {
                        prefix_word: parsed.prefix_word,
                        input_geometry: (parsed.input_geometry != 0)
                            .then_some(parsed.input_geometry),
                        output_geometry: parsed.output_geometry,
                        settings,
                        deviations: parsed
                            .deviations
                            .into_iter()
                            .map(|(field, value)| (field.to_owned(), value))
                            .collect(),
                    },
                ));
                continue;
            }
            let mut omitted = Vec::new();
            if parsed.source_group != 0 {
                omitted.push("the source mesh group");
                let captured = records.group_body_references(ctx, parsed.source_group)?;
                if captured.references.iter().any(|body| *body != 0) {
                    omitted.push("the source mesh body references");
                }
            }
            if parsed.input_geometry != 0 {
                omitted.push("the input geometry reference");
            }
            if parsed.output_geometry.is_some() {
                omitted.push("the output geometry reference");
            }
            if parsed.prefix_word.is_some() {
                omitted.push("the scope prefix word");
            }
            if !parsed.deviations.is_empty() {
                omitted.push("the nonstandard scope fields");
            }
            match parsed.fields {
                MeshOperationFields::Section { .. } => {
                    omitted.push("the section group and sketch reference slots");
                }
                MeshOperationFields::Reduce { .. }
                | MeshOperationFields::Repair { .. }
                | MeshOperationFields::Remesh { .. }
                | MeshOperationFields::Smooth { .. }
                | MeshOperationFields::Shell { .. }
                | MeshOperationFields::ReverseNormals
                | MeshOperationFields::Remove => {}
            }
            out.omitted(scope, &omitted);
            continue;
        }
        let sources = {
            let Ok(parsed) = records.conversion_scope(ctx, scope.record_index)? else {
                continue;
            };
            let mut omitted = Vec::new();
            if let Some(method) = parsed.control.filter(|_| parsed.tail_error.is_none()) {
                out.operations.push((
                    scope.id.clone(),
                    DesignMeshOperation {
                        prefix_word: parsed.prefix_word,
                        input_geometry: None,
                        output_geometry: None,
                        settings: DesignMeshSettings::Convert { method },
                        deviations: parsed
                            .deviations
                            .iter()
                            .map(|(field, value)| ((*field).to_owned(), *value))
                            .collect(),
                    },
                ));
            } else {
                if parsed.control.is_some() {
                    omitted.push("the conversion method selector");
                }
                if parsed.prefix_word.is_some() {
                    omitted.push("the scope prefix word");
                }
                if !parsed.deviations.is_empty() {
                    omitted.push("the nonstandard scope fields");
                }
            }
            if parsed.tail_control.is_some() {
                omitted.push("the output envelope word");
            }
            if parsed.output_wrappers.iter().any(|wrapper| *wrapper != 0) {
                omitted.push("the output wrapper references");
            }
            let (mut guid, mut control, mut body) = (false, false, false);
            for wrapper in &parsed.output_wrappers {
                if let Ok(output) = records.conversion_output(*wrapper) {
                    guid |= !output.guid.is_empty();
                    control |= output.control.is_some();
                    body |= output.body.is_some();
                }
            }
            if guid {
                omitted.push("the output wrapper GUIDs");
            }
            if control {
                omitted.push("the output wrapper controls");
            }
            if body {
                omitted.push("the output wrapper body references");
            }
            out.omitted(scope, &omitted);
            let mut sources = ctx.alloc_filled(
                parsed.input_wrappers.len(),
                DesignMeshSource::default(),
                "retain F3D mesh conversion sources",
            )?;
            for (held, wrapper) in sources.iter_mut().zip(parsed.input_wrappers) {
                *held = source(
                    (wrapper != 0).then_some(wrapper),
                    (wrapper != 0)
                        .then(|| records.conversion_input_group(wrapper).ok())
                        .flatten(),
                )?;
            }
            sources
        };
        out.sources.push((scope.id.clone(), sources));
    }
    Ok(out)
}

const FACE_GROUPS_KIND: &str = "GenerateFaceGroups";

/// One record reference slot of a mesh operation scope.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MeshReference<'a> {
    Null,
    Local(u32),
    TypedLocal { target: u32, inline_type: &'a str },
    Other(&'a [u8]),
}

impl MeshReference<'_> {
    /// The record of the stream that the reference names.
    fn local(self) -> Option<u32> {
        match self {
            Self::Local(target) | Self::TypedLocal { target, .. } => Some(target),
            Self::Null | Self::Other(_) => None,
        }
    }
}

/// Read the reference slot at the position of `view` and advance past it.
fn read_reference_slot<'a>(
    view: &mut View<'a>,
    field: &'static str,
) -> Result<MeshReference<'a>, MeshOperationFraming> {
    let start = view.position() - view.start();
    let mut end = start;
    let reference = take_reference(view.window(), &mut end).ok_or(MeshOperationFraming(field))?;
    let at = view
        .start()
        .checked_add(end)
        .ok_or(MeshOperationFraming(field))?;
    view.seek(at).ok_or(MeshOperationFraming(field))?;
    if end == start + 1 {
        return Ok(MeshReference::Null);
    }
    if let Some((target, inline_type)) = reference.into_local() {
        if let Some(target) = u32::try_from(target).ok().filter(|target| *target != 0) {
            return Ok(match inline_type {
                Some(inline_type) => MeshReference::TypedLocal {
                    target,
                    inline_type,
                },
                None => MeshReference::Local(target),
            });
        }
    }
    Ok(MeshReference::Other(&view.window()[start..end]))
}

pub(crate) mod combine;
pub(crate) mod convert;
pub(crate) mod plane_cut;
pub(crate) mod separate;
pub(crate) mod tessellate;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MeshOperationKind {
    Section,
    Reduce,
    Repair,
    Remesh,
    Smooth,
    Shell,
    ReverseNormals,
    Remove,
}

impl MeshOperationKind {
    pub(crate) fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "MeshSection" => Self::Section,
            "MeshReduce" => Self::Reduce,
            "MeshRepair" => Self::Repair,
            "MeshRemesh" => Self::Remesh,
            "MeshSmooth" => Self::Smooth,
            "MeshShell" => Self::Shell,
            "MeshReverseNormals" => Self::ReverseNormals,
            "MeshRemove" => Self::Remove,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MeshOperationFields {
    Section {
        section_group: u32,
        sketch_scope: u32,
    },
    Reduce {
        tolerance_owner: u32,
        distribution: u32,
        proportion_owner: u32,
        target: u32,
        face_count_owner: u32,
    },
    Repair {
        density_owner: u32,
        offset_owner: u32,
        rebuild_mode: u32,
        method: u32,
    },
    Remesh {
        density_owner: Option<u32>,
        preserve_sharp_edges: bool,
        distribution: u32,
        shape_preservation_owner: Option<u32>,
        preserve_boundaries: bool,
        edge_length_owner: Option<u32>,
        target: u32,
    },
    Smooth {
        smoothness_owner: u32,
    },
    Shell {
        thickness_owner: u32,
    },
    ReverseNormals,
    Remove,
}

/// The settings of the operations whose scope the design layer states.
fn stated_settings(fields: MeshOperationFields) -> Option<DesignMeshSettings> {
    let owner = |record: u32| (record != 0).then_some(record);
    Some(match fields {
        MeshOperationFields::Reduce {
            tolerance_owner,
            distribution,
            proportion_owner,
            target,
            face_count_owner,
        } => DesignMeshSettings::Reduce {
            tolerance_owner: owner(tolerance_owner),
            distribution,
            proportion_owner: owner(proportion_owner),
            target,
            face_count_owner: owner(face_count_owner),
        },
        MeshOperationFields::Smooth { smoothness_owner } => DesignMeshSettings::Smooth {
            smoothness_owner: owner(smoothness_owner),
        },
        MeshOperationFields::ReverseNormals => DesignMeshSettings::ReverseNormals,
        MeshOperationFields::Remove => DesignMeshSettings::Remove,
        MeshOperationFields::Repair {
            density_owner,
            offset_owner,
            rebuild_mode,
            method,
        } => DesignMeshSettings::Repair {
            density_owner: owner(density_owner),
            offset_owner: owner(offset_owner),
            rebuild_mode,
            method,
        },
        MeshOperationFields::Remesh {
            density_owner,
            preserve_sharp_edges,
            distribution,
            shape_preservation_owner,
            preserve_boundaries,
            edge_length_owner,
            target,
        } => DesignMeshSettings::Remesh {
            density_owner,
            preserve_sharp_edges,
            distribution,
            shape_preservation_owner,
            preserve_boundaries,
            edge_length_owner,
            target,
        },
        MeshOperationFields::Shell { thickness_owner } => DesignMeshSettings::Shell {
            thickness_owner: owner(thickness_owner),
        },
        MeshOperationFields::Section { .. } => return None,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MeshOperationScope {
    pub(crate) prefix_word: Option<u32>,
    pub(crate) fields: MeshOperationFields,
    pub(crate) output_geometry: Option<u32>,
    pub(crate) input_geometry: u32,
    pub(crate) source_group: u32,
    pub(crate) tail_error: Option<MeshOperationFraming>,
    pub(crate) deviations: Vec<(&'static str, u32)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct MeshOperationFraming(pub(crate) &'static str);

pub(crate) struct MeshOperationBodyReferences {
    pub(crate) declared_count: Option<u32>,
    pub(crate) member_references: Vec<u32>,
    pub(crate) references: Vec<u32>,
    pub(crate) selections: Vec<Option<[u32; 2]>>,
    pub(crate) framing: Option<MeshOperationFraming>,
}

impl std::fmt::Display for MeshOperationFraming {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.0)
    }
}

/// The two selection words after the body reference of a source member: a
/// reference, the first word, two GUID texts, and the second word.
fn selection_words(cursor: &mut Cursor<'_>) -> Option<[u32; 2]> {
    cursor.reference("source member selection reference").ok()?;
    let first = cursor.u32("source member selection word").ok()?;
    for _ in 0..2 {
        let (guid, end) = crate::bytes::lp_utf16_bounded(cursor.bytes, cursor.at, 36..=36)?;
        cadmpeg_core::text::is_guid_hyphenated(&guid).then_some(())?;
        cursor.at = end;
    }
    Some([first, cursor.u32("source member selection word").ok()?])
}

/// The records that lead from a mesh operation to the mesh bodies it takes.
#[derive(Clone, Copy)]
enum SourceRecord {
    Group,
    Member,
    Body,
}

/// A cursor over the scope of one operation whose reader keeps each field that
/// it reads before the framing breaks.
struct ScopeCursor<'a>(View<'a>);

impl ScopeCursor<'_> {
    fn word(&mut self, field: &'static str) -> Result<u32, MeshOperationFraming> {
        self.0.u32_le().ok_or(MeshOperationFraming(field))
    }

    fn byte(&mut self, field: &'static str) -> Result<u8, MeshOperationFraming> {
        self.0.u8().ok_or(MeshOperationFraming(field))
    }
}

struct Cursor<'a> {
    bytes: &'a [u8],
    at: usize,
    deviations: Vec<(&'static str, u32)>,
}

impl Cursor<'_> {
    fn u8(&mut self, field: &'static str) -> Result<u8, MeshOperationFraming> {
        let mut view = View::over_retained(self.bytes);
        view.seek(self.at).ok_or(MeshOperationFraming(field))?;
        let value = view.u8().ok_or(MeshOperationFraming(field))?;
        self.at += 1;
        Ok(value)
    }

    fn u32(&mut self, field: &'static str) -> Result<u32, MeshOperationFraming> {
        let value = View::u32_le_at(self.bytes, self.at).ok_or(MeshOperationFraming(field))?;
        self.at += 4;
        Ok(value)
    }

    fn optional_reference(
        &mut self,
        field: &'static str,
    ) -> Result<Option<u32>, MeshOperationFraming> {
        let start = self.at;
        let reference =
            take_reference(self.bytes, &mut self.at).ok_or(MeshOperationFraming(field))?;
        if self.at == start + 1 {
            return Ok(None);
        }
        reference
            .local()
            .filter(|_| self.at == start + header::LEN)
            .and_then(|(target, _)| u32::try_from(target).ok())
            .filter(|target| *target != 0)
            .map(Some)
            .ok_or(MeshOperationFraming(field))
    }

    fn reference(&mut self, field: &'static str) -> Result<u32, MeshOperationFraming> {
        self.optional_reference(field)?
            .ok_or(MeshOperationFraming(field))
    }

    fn expect_u8(&mut self, field: &'static str, expected: u8) -> Result<(), MeshOperationFraming> {
        let value = self.u8(field)?;
        if value != expected {
            self.deviations.push((field, u32::from(value)));
        }
        Ok(())
    }

    fn boolean(&mut self, field: &'static str) -> Result<bool, MeshOperationFraming> {
        let value = self.u8(field)?;
        if value > 1 {
            self.deviations.push((field, u32::from(value)));
        }
        Ok(value == 1)
    }

    fn expect_u32(
        &mut self,
        field: &'static str,
        expected: u32,
    ) -> Result<(), MeshOperationFraming> {
        let value = self.u32(field)?;
        if value != expected {
            self.deviations.push((field, value));
        }
        Ok(())
    }
}

pub(crate) fn read_scope(
    kind: MeshOperationKind,
    scope: &[u8],
) -> Result<MeshOperationScope, MeshOperationFraming> {
    if scope
        .get(prefix::ZERO_RUN_9..prefix::FLAG)
        .is_none_or(|run| run.iter().any(|byte| *byte != 0))
    {
        return Err(MeshOperationFraming("scope zero run"));
    }
    let mut cursor = Cursor {
        bytes: scope,
        at: prefix::FLAG,
        deviations: Vec::new(),
    };
    let prefix_word = match cursor.u8("scope flag")? {
        0 => None,
        1 => Some(cursor.u32("scope prefix word")?),
        _ => return Err(MeshOperationFraming("scope flag")),
    };
    let fields = match kind {
        MeshOperationKind::Section => MeshOperationFields::Section {
            section_group: cursor
                .optional_reference("section group reference")?
                .unwrap_or(0),
            sketch_scope: cursor
                .optional_reference("sketch scope reference")?
                .unwrap_or(0),
        },
        MeshOperationKind::Reduce => {
            let tolerance_owner = cursor
                .optional_reference("tolerance owner reference")?
                .unwrap_or(0);
            let distribution = cursor.u32("distribution selector")?;
            cursor.expect_u8("reduce-byte-after-distribution", 0)?;
            let proportion_owner = cursor
                .optional_reference("proportion owner reference")?
                .unwrap_or(0);
            let target = cursor.u32("target selector")?;
            MeshOperationFields::Reduce {
                tolerance_owner,
                distribution,
                proportion_owner,
                target,
                face_count_owner: cursor
                    .optional_reference("face-count owner reference")?
                    .unwrap_or(0),
            }
        }
        MeshOperationKind::Repair => MeshOperationFields::Repair {
            density_owner: cursor
                .optional_reference("density owner reference")?
                .unwrap_or(0),
            offset_owner: cursor
                .optional_reference("offset owner reference")?
                .unwrap_or(0),
            rebuild_mode: cursor.u32("rebuild selector")?,
            method: cursor.u32("method selector")?,
        },
        MeshOperationKind::Remesh => {
            let density_owner = cursor.optional_reference("density owner reference")?;
            let preserve_sharp_edges = cursor.boolean("sharp-edges flag")?;
            let distribution = cursor.u32("distribution selector")?;
            let shape_preservation_owner =
                cursor.optional_reference("shape-preservation owner reference")?;
            let preserve_boundaries = cursor.boolean("preserve-boundaries flag")?;
            MeshOperationFields::Remesh {
                density_owner,
                preserve_sharp_edges,
                distribution,
                shape_preservation_owner,
                preserve_boundaries,
                edge_length_owner: cursor.optional_reference("edge-length owner reference")?,
                target: cursor.u32("target selector")?,
            }
        }
        MeshOperationKind::Smooth => MeshOperationFields::Smooth {
            smoothness_owner: cursor
                .optional_reference("smoothness owner reference")?
                .unwrap_or(0),
        },
        MeshOperationKind::Shell => MeshOperationFields::Shell {
            thickness_owner: cursor
                .optional_reference("thickness owner reference")?
                .unwrap_or(0),
        },
        MeshOperationKind::ReverseNormals => MeshOperationFields::ReverseNormals,
        MeshOperationKind::Remove => MeshOperationFields::Remove,
    };
    let mut output_geometry = None;
    let mut input_geometry = 0;
    let mut source_group = 0;
    let tail_error = (|| {
        if matches!(fields, MeshOperationFields::Remove) {
            source_group = cursor.reference("source group reference")?;
            return Ok(());
        }
        output_geometry = cursor.optional_reference("output geometry reference")?;
        input_geometry = cursor.reference("input geometry reference")?;
        cursor.expect_u32("tail-word-after-input-geometry", 0)?;
        source_group = cursor.reference("source group reference")?;
        cursor.expect_u8("tail-byte-after-source-group", 0)
    })()
    .err();
    Ok(MeshOperationScope {
        prefix_word,
        fields,
        output_geometry,
        input_geometry,
        source_group,
        tail_error,
        deviations: cursor.deviations,
    })
}

pub(crate) struct MeshOperationRecords<'a> {
    bytes: View<'a>,
    meta: std::sync::Arc<crate::metastream::MetaStream>,
    primary: std::collections::HashMap<u64, Option<usize>>,
    secondary: std::collections::HashMap<u64, Option<usize>>,
    registrations: std::collections::HashMap<u64, Option<usize>>,
}

impl<'a> MeshOperationRecords<'a> {
    pub(crate) fn index(
        bytes: View<'a>,
        meta: std::sync::Arc<crate::metastream::MetaStream>,
    ) -> Self {
        fn insert(
            index: &mut std::collections::HashMap<u64, Option<usize>>,
            entity: u64,
            ordinal: usize,
        ) {
            index
                .entry(entity)
                .and_modify(|entry| *entry = None)
                .or_insert(Some(ordinal));
        }
        let mut primary = std::collections::HashMap::new();
        let mut secondary = std::collections::HashMap::new();
        let mut registrations = std::collections::HashMap::new();
        for (ordinal, record) in meta.records.iter().enumerate() {
            insert(&mut primary, record.entity_id, ordinal);
        }
        for (ordinal, record) in meta.secondary_records.iter().enumerate() {
            insert(&mut secondary, record.entity_id, ordinal);
        }
        for (ordinal, row) in meta.types.iter().enumerate() {
            for &entity in row.entities.values() {
                insert(&mut registrations, entity, ordinal);
            }
        }
        Self {
            bytes,
            meta,
            primary,
            secondary,
            registrations,
        }
    }

    pub(crate) fn validate_scope(
        &self,
        kind: MeshOperationKind,
        scope_index: u32,
    ) -> Result<View<'a>, MeshOperationFraming> {
        let (guid, version) = match kind {
            MeshOperationKind::Section => ("8FFFCBD2-7102-4A62-BCA0-8229A3C3B9DB", 1),
            MeshOperationKind::Reduce => ("BE693D4C-741E-4794-A93E-5BFED71E9E13", 2),
            MeshOperationKind::Repair => ("68691143-5EE3-428E-9CD3-F728E4718559", 4),
            MeshOperationKind::Remesh => ("828DDA62-2750-447D-8728-06C9B7C2B117", 2),
            MeshOperationKind::Smooth => ("F84CD988-9696-458D-8AF3-795D12E6B9EF", 2),
            MeshOperationKind::Shell => ("1514CDB8-BB81-4895-A953-7B12F4504F99", 2),
            MeshOperationKind::ReverseNormals => ("4AB7A6BD-C40C-4C44-B7CA-0D415B6E4412", 0),
            MeshOperationKind::Remove => ("57A2E341-A23A-469D-B41D-59B57A9AD8B8", 0),
        };
        let base = if matches!(kind, MeshOperationKind::Remove) {
            "63A5A106-D239-4D6B-A96B-319CA9B9BA6A"
        } else {
            "90B8D2C6-05BB-4D0F-89EF-83AAC46CA1FF"
        };
        self.record(
            scope_index,
            "operation scope record",
            guid,
            base,
            "Fusion",
            Some(version),
        )
    }

    fn record(
        &self,
        record_index: u32,
        field: &'static str,
        guid: &str,
        base: &str,
        module: &str,
        version: Option<u32>,
    ) -> Result<View<'a>, MeshOperationFraming> {
        let error = MeshOperationFraming(field);
        if record_index == 0 {
            return Err(error);
        }
        let entity = u64::from(record_index);
        let ordinal = self.primary.get(&entity).copied().flatten().ok_or(error)?;
        let indexed = &self.meta.records[ordinal];
        let start = usize::try_from(indexed.bulk_offset).map_err(|_| error)?;
        let end = match self.meta.records.get(ordinal + 1) {
            Some(next) => usize::try_from(next.bulk_offset).map_err(|_| error)?,
            None => self.bytes.window().len(),
        };
        if start >= end
            || end > self.bytes.window().len()
            || ordinal.checked_sub(1).is_some_and(|previous| {
                self.meta.records[previous].bulk_offset >= indexed.bulk_offset
            })
        {
            return Err(error);
        }
        let member_end = if let Some(nested_index) = self.secondary.get(&entity) {
            let nested = &self.meta.secondary_records[nested_index.ok_or(error)?];
            let at = usize::try_from(nested.bulk_offset).map_err(|_| error)?;
            if at <= start || at >= end {
                return Err(error);
            }
            let tag = record_header_class_tag(self.bytes.window(), at, end, entity).ok_or(error)?;
            dynamic_type(&self.meta, &tag).ok_or(error)?;
            at
        } else {
            end
        };
        let tag =
            record_header_class_tag(self.bytes.window(), start, member_end, entity).ok_or(error)?;
        let (ordinal, kind) = dynamic_type(&self.meta, &tag).ok_or(error)?;
        if !kind.type_guid.as_str().eq_ignore_ascii_case(guid)
            || !kind
                .base_type_guid
                .value()
                .is_some_and(|value| value.as_str().eq_ignore_ascii_case(base))
            || version.is_some_and(|version| kind.version != version)
            || kind.module != module
            || self.registrations.get(&entity).copied().flatten() != Some(ordinal)
        {
            return Err(error);
        }
        let start = self.bytes.start().checked_add(start).ok_or(error)?;
        let end = self.bytes.start().checked_add(member_end).ok_or(error)?;
        let record = self.bytes.child(start, end).ok_or(error)?;
        Ok(record)
    }

    fn source_record(
        &self,
        record_index: u32,
        field: &'static str,
        source: SourceRecord,
    ) -> Result<View<'a>, MeshOperationFraming> {
        let (guid, base, module, version) = match source {
            SourceRecord::Group => (
                mesh::MESH_OPERATION_GROUP_TYPE_GUID,
                mesh::MESH_OPERATION_GROUP_BASE_TYPE_GUID,
                mesh::FUSION_MODULE,
                Some(0),
            ),
            SourceRecord::Member => (
                mesh::MESH_OPERATION_MEMBER_TYPE_GUID,
                mesh::MESH_OPERATION_MEMBER_BASE_TYPE_GUID,
                mesh::FUSION_MODULE,
                Some(0),
            ),
            SourceRecord::Body => (
                mesh::MESH_BODY_TYPE_GUID,
                mesh::MESH_BODY_BASE_TYPE_GUID,
                mesh::PARAMESH_MODULE,
                None,
            ),
        };
        self.record(record_index, field, guid, base, module, version)
    }

    /// The bytes of a group or member record that starts with its zero run.
    fn source_list_record(
        &self,
        record_index: u32,
        field: &'static str,
        source: SourceRecord,
    ) -> Result<&'a [u8], MeshOperationFraming> {
        let record = self.source_record(record_index, field, source)?.window();
        if record
            .get(member::ZERO_RUN_10..member::BODY_REFERENCE)
            .is_none_or(|run| run.iter().any(|byte| *byte != 0))
        {
            return Err(MeshOperationFraming(field));
        }
        Ok(record)
    }

    pub(crate) fn group_body_references(
        &self,
        ctx: &DecodeContext<'_>,
        group: u32,
    ) -> Result<MeshOperationBodyReferences, CodecError> {
        let mut captured = MeshOperationBodyReferences {
            declared_count: None,
            member_references: Vec::new(),
            references: Vec::new(),
            selections: Vec::new(),
            framing: None,
        };
        let result = (|| -> Result<Result<(), MeshOperationFraming>, CodecError> {
            let record =
                match self.source_list_record(group, "source group record", SourceRecord::Group) {
                    Ok(record) => record,
                    Err(error) => return Ok(Err(error)),
                };
            let mut cursor = Cursor {
                bytes: record,
                at: group::MEMBER_COUNT,
                deviations: Vec::new(),
            };
            let declared = match cursor.u32("source group member count") {
                Ok(declared) => declared,
                Err(error) => return Ok(Err(error)),
            };
            captured.declared_count = Some(declared);
            let complete = cadmpeg_core::decode::bounded_len(
                u64::from(declared),
                header::LEN,
                record.len() - cursor.at,
            );
            let count = complete.unwrap_or((record.len() - cursor.at) / header::LEN);
            if count == 0 {
                return Ok(Err(MeshOperationFraming("source group member count")));
            }
            captured.references = ctx.alloc_filled(count, 0, "F3D mesh operation source bodies")?;
            captured.member_references =
                ctx.alloc_filled(count, 0, "F3D mesh operation source member references")?;
            captured.selections =
                ctx.alloc_filled(count, None, "F3D mesh operation source member selections")?;
            let mut failure = complete
                .is_none()
                .then_some(MeshOperationFraming("source group member count"));
            for ((member, body), selection) in captured
                .member_references
                .iter_mut()
                .zip(&mut captured.references)
                .zip(&mut captured.selections)
            {
                let index = match cursor.reference("source group member reference") {
                    Ok(index) => index,
                    Err(error) => {
                        failure.get_or_insert(error);
                        break;
                    }
                };
                *member = index;
                let read = (|| -> Result<_, MeshOperationFraming> {
                    let record = self.source_list_record(
                        index,
                        "source member record",
                        SourceRecord::Member,
                    )?;
                    let mut cursor = Cursor {
                        bytes: record,
                        at: member::BODY_REFERENCE,
                        deviations: Vec::new(),
                    };
                    let body = cursor.reference("source member body reference")?;
                    Ok((body, selection_words(&mut cursor)))
                })();
                match read {
                    Ok((index, words)) => {
                        *body = index;
                        *selection = words;
                        if let Err(error) =
                            self.source_record(index, "source body record", SourceRecord::Body)
                        {
                            failure.get_or_insert(error);
                        }
                    }
                    Err(error) => {
                        failure.get_or_insert(error);
                    }
                }
            }
            Ok(match failure {
                Some(error) => Err(error),
                None => Ok(()),
            })
        })()?;
        captured.framing = result.err();
        Ok(captured)
    }
}

#[cfg(test)]
mod tests;
