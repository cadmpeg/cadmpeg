// SPDX-License-Identifier: Apache-2.0
//! Subfigures: the definitions of Type 308 and the instances of Type 408, and
//! with connect points the definitions of Type 320 and the instances of Type
//! 420.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::ids::{BodyId, OccurrenceId, ShellId};
use cadmpeg_ir::products::{Occurrence, ProductDefinition, Storage};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::unknown::part::Cause;
use cadmpeg_ir::CadIr;

use super::super::geometry::SourceSequences;
use super::super::properties::{
    attached_properties, attached_property, PropertyRead, PropertyValue,
};
use super::super::{
    entity_record, pointer, push_attributed_loss, push_entity_loss, push_entity_loss_needing,
    retained_note,
};
use super::{
    placement_affine, subfigure_definition_directory_fields,
    subfigure_definition_label_display_valid, PlacementFailure, PlacementRejection,
    SubfigureDirectoryFields,
};
use crate::directory::{stated_target, DirectoryEntry};
use crate::global::{GlobalTable, ProjectedGlobal};
use crate::loss::IgesLossCode;
use crate::parameter::{ParameterRecord, TrailingPointerAnalysis};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Subfigure {
    Plain,
    Network,
}

impl Subfigure {
    const ALL: [Self; 2] = [Self::Plain, Self::Network];

    const fn definition_type(self) -> i64 {
        match self {
            Self::Plain => 308,
            Self::Network => 320,
        }
    }

    const fn instance_type(self) -> i64 {
        match self {
            Self::Plain => 408,
            Self::Network => 420,
        }
    }

    const fn name(self) -> &'static str {
        match self {
            Self::Plain => "subfigure",
            Self::Network => "network",
        }
    }

    const fn instance_name(self) -> &'static str {
        match self {
            Self::Plain => "subfigure-instance",
            Self::Network => "network instance",
        }
    }
}

pub(super) struct Sources<'a> {
    pub(super) directory: &'a [DirectoryEntry],
    pub(super) entries: &'a crate::directory::SeqIndex<&'a DirectoryEntry>,
    pub(super) records: &'a BTreeMap<u32, &'a ParameterRecord>,
    pub(super) global: &'a ProjectedGlobal,
    pub(super) sequences: &'a SourceSequences,
    pub(super) trailing_pointer_analysis: &'a BTreeMap<u32, TrailingPointerAnalysis>,
}

struct Definition {
    kind: Subfigure,
    depth: usize,
    name: Option<String>,
    members: Vec<u32>,
    connect_points: Vec<Option<u32>>,
    transform: Option<Transform>,
    fields_valid: bool,
    noncanonical_use_flag: bool,
}

struct Instance {
    kind: Subfigure,
    definition: u32,
    connect_points: Vec<Option<u32>>,
    fields: InstanceFields,
}

enum InstanceFields {
    Valid(Transform),
    Damaged,
    Unplaced(PlacementFailure),
}

struct NetworkFields {
    valid: bool,
    connect_points: Option<Vec<Option<u32>>>,
}

impl<'a> Sources<'a> {
    fn entries_of(&self, entity_type: i64) -> impl Iterator<Item = &'a DirectoryEntry> {
        self.directory
            .iter()
            .filter(move |entry| entry.entity_type == entity_type && entry.form == 0)
    }

    /// The name that the Type 406 Form 15 properties of an instance state.
    fn instance_name(&self, entry: &DirectoryEntry, losses: &mut Vec<LossNote>) -> Option<String> {
        match attached_property(
            attached_properties(self.trailing_pointer_analysis, entry.sequence),
            15,
            self.entries,
            self.records,
        ) {
            PropertyRead::Conflicting => {
                push_attributed_loss(
                    losses,
                    entry,
                    IgesLossCode::OccurrenceNameAmbiguous,
                    format_args!("instance has conflicting valid Type 406 Form 15 names"),
                );
                None
            }
            PropertyRead::Value {
                value: PropertyValue::Name(name),
                ..
            } => Some(String::from_utf8_lossy(name).into_owned()),
            _ => None,
        }
    }

    fn network_fields(
        &self,
        kind: Subfigure,
        record: &ParameterRecord,
        start: usize,
        flag: Option<i64>,
    ) -> NetworkFields {
        if kind == Subfigure::Plain {
            return NetworkFields {
                valid: true,
                connect_points: Some(Vec::new()),
            };
        }
        let (Some(i1), Some(i2), Some(i3)) = (
            start.checked_add(1_usize),
            start.checked_add(2_usize),
            start.checked_add(3_usize),
        ) else {
            return NetworkFields {
                valid: false,
                connect_points: None,
            };
        };
        let display_valid = record.integer_or(i2, 0).is_some_and(|value| {
            value == 0
                || stated_target(value, self.entries)
                    .is_some_and(|target| target.entity_type == 312)
        });
        NetworkFields {
            valid: flag.is_some_and(|value| matches!(value, 0..=2))
                && record.string_or_empty(i1).is_some()
                && display_valid,
            connect_points: network_connect_points(
                record,
                i3,
                self.entries,
                self.global.global_table(),
            ),
        }
    }

    fn definition(
        &self,
        kind: Subfigure,
        entry: &DirectoryEntry,
        ctx: &DecodeContext<'_>,
    ) -> Result<Result<Definition, &'static str>, CodecError> {
        let Some(record) = self.records.get(&entry.sequence).copied() else {
            return Ok(Err("Parameter Data record is missing"));
        };
        let depth = record
            .integer(1)
            .and_then(|value| usize::try_from(value).ok());
        let count = record.count(3);
        let members = count.and_then(|count| definition_members(record, count));
        let (Some(depth), Some(count), Some(members)) = (depth, count, members) else {
            return Ok(Err(match kind {
                Subfigure::Plain => "subfigure depth, member count, or member pointer is invalid",
                Subfigure::Network => "network definition header or member list is invalid",
            }));
        };
        let Some(start) = count.checked_add(4_usize) else {
            return Ok(Err("network definition header or member list is invalid"));
        };
        let network = self.network_fields(kind, record, start, record.integer(start));
        let Some(connect_points) = network.connect_points else {
            return Ok(Err("network definition connect-point count is invalid"));
        };
        let directory_fields =
            subfigure_definition_directory_fields(entry, self.global.global_table());
        let transform = super::super::try_entry_transform(
            entry,
            self.entries,
            self.records,
            self.global.matrix_context(),
            ctx,
        )?;
        let raw_name = record.string(2);
        let name = raw_name
            .and_then(|bytes| std::str::from_utf8(bytes).ok())
            .filter(|name| !name.is_empty())
            .map(str::to_owned);
        let fields_valid = raw_name.is_some_and(|name| !name.is_empty())
            && network.valid
            && directory_fields != SubfigureDirectoryFields::Invalid
            && subfigure_definition_label_display_valid(entry, self.entries)
            && transform.is_some();
        Ok(Ok(Definition {
            kind,
            depth,
            name,
            members,
            connect_points,
            transform,
            fields_valid,
            noncanonical_use_flag: directory_fields
                == SubfigureDirectoryFields::NoncanonicalUseFlag,
        }))
    }
}

pub(super) fn project(
    ir: &mut CadIr,
    sources: &Sources<'_>,
    decoded: &mut BTreeSet<u32>,
    losses: &mut Vec<LossNote>,
    ctx: &DecodeContext<'_>,
) -> Result<(BTreeMap<u32, PlacementRejection>, Vec<OccurrenceId>), CodecError> {
    let entries = sources.entries;
    let global = sources.global;
    let mut rejections = BTreeMap::new();
    let mut definitions = BTreeMap::<u32, Definition>::new();
    let mut instances = BTreeMap::<u32, Instance>::new();
    for kind in Subfigure::ALL {
        for entry in sources.entries_of(kind.definition_type()) {
            match sources.definition(kind, entry, ctx)? {
                Ok(definition) => {
                    definitions.insert(entry.sequence, definition);
                }
                Err(reason) => {
                    push_entity_loss(losses, entry, Cause::Unreadable, format_args!("{reason}"));
                }
            }
        }
        for entry in sources.entries_of(kind.instance_type()) {
            let Some(record) = sources.records.get(&entry.sequence).copied() else {
                rejections.insert(entry.sequence, PlacementRejection::MissingRecord);
                push_entity_loss(
                    losses,
                    entry,
                    Cause::Unreadable,
                    format_args!("Parameter Data record is missing"),
                );
                continue;
            };
            let definition = pointer(record, 1).filter(|sequence| {
                definitions
                    .get(sequence)
                    .is_some_and(|definition| definition.kind == kind)
            });
            let network = sources.network_fields(kind, record, 8, record.integer_or(8, 0));
            let (local_transform, placement) = match placement_affine(
                entry,
                record,
                entries,
                sources.records,
                global.matrix_context(),
                ctx,
            ) {
                Ok((_, transform)) => (Some(transform), None),
                Err(error) => (None, Some(error.non_resource()?)),
            };
            if placement.is_some() {
                rejections.insert(entry.sequence, PlacementRejection::InvalidPlacement);
            }
            let (Some(definition), Some(connect_points)) =
                (definition, network.connect_points.as_ref())
            else {
                rejections
                    .entry(entry.sequence)
                    .or_insert(match definition {
                        Some(definition) => PlacementRejection::InvalidMetadata { definition },
                        None => PlacementRejection::InvalidDefinition,
                    });
                let reason = match kind {
                    Subfigure::Plain => "subfigure-instance definition pointer is invalid",
                    Subfigure::Network => "network instance definition or count is invalid",
                };
                let placement_damaged = placement
                    .as_ref()
                    .is_some_and(|failure| failure.cause() == Cause::Unreadable);
                push_entity_loss_needing(
                    losses,
                    entry,
                    pointer(record, 1).filter(|target| {
                        definition.is_none()
                            && entries
                                .get(*target)
                                .is_none_or(|target| target.entity_type == kind.definition_type())
                            && network.connect_points.is_some()
                            && !placement_damaged
                            && network.valid
                    }),
                    Cause::Unreadable,
                    format_args!("{reason}"),
                );
                continue;
            };
            let fields = match (placement, local_transform) {
                _ if !network.valid => InstanceFields::Damaged,
                (Some(failure), _) => InstanceFields::Unplaced(failure),
                (None, Some(transform)) => InstanceFields::Valid(transform),
                (None, None) => InstanceFields::Damaged,
            };
            instances.insert(
                entry.sequence,
                Instance {
                    kind,
                    definition,
                    connect_points: connect_points.clone(),
                    fields,
                },
            );
        }
    }

    let looped = cadmpeg_core::graph::keyed_cycles(definitions.iter().map(|(sequence, row)| {
        let instances = row
            .members
            .iter()
            .filter_map(|member| instances.get(member));
        (*sequence, instances.map(|instance| instance.definition))
    }))
    .unordered()
    .collect::<BTreeSet<_>>();
    let member = |owner: u32, member: u32, depth: usize, kind: Subfigure| {
        let Some(member_entry) = entries.get(member) else {
            return Member::Needed(member);
        };
        let instance_types = Subfigure::ALL.map(Subfigure::instance_type);
        if !instance_types.contains(&member_entry.entity_type) {
            return Member::Held;
        }
        let Some(instance) = instances.get(&member) else {
            return Member::Needed(member);
        };
        match definitions.get(&instance.definition) {
            Some(child) if child.depth >= depth => {
                if kind == Subfigure::Plain
                    && child.fields_valid
                    && matches!(instance.fields, InstanceFields::Valid(_))
                    && !looped.contains(&owner)
                {
                    Member::NoncanonicalDepth {
                        member,
                        child_definition: instance.definition,
                        child_depth: child.depth,
                    }
                } else {
                    Member::TooDeep(member)
                }
            }
            Some(child)
                if child.fields_valid && matches!(instance.fields, InstanceFields::Valid(_)) =>
            {
                Member::Held
            }
            _ => Member::Needed(member),
        }
    };
    for kind in Subfigure::ALL {
        for (sequence, definition) in definitions.iter().filter(|(_, row)| row.kind == kind) {
            let members = definition
                .members
                .iter()
                .map(|member_seq| member(*sequence, *member_seq, definition.depth, kind))
                .collect::<Vec<_>>();
            if let Some(entry) = entries.get(*sequence).copied() {
                settle_definition(losses, decoded, entry, definition, &members, kind);
            }
        }
    }
    let projection = if ctx.container_only() {
        NeutralSubfigureProjection::default()
    } else {
        let acyclic = decoded.difference(&looped).copied().collect();
        project_neutral_subfigures(ir, sources, &definitions, &instances, &acyclic, losses, ctx)?
    };
    let (projected_defs, projected_instances, root_occurrences) = (
        projection.defs,
        projection.instances,
        projection.root_occurrences,
    );
    if !ctx.container_only() {
        for kind in Subfigure::ALL {
            for sequence in definitions
                .iter()
                .filter(|(_, row)| row.kind == kind)
                .map(|(sequence, _)| *sequence)
            {
                if decoded.contains(&sequence) && !projected_defs.contains(&sequence) {
                    if let Some(entry) = entries.get(sequence).copied() {
                        losses.push(retained_note(entry));
                    }
                }
            }
        }
    }
    for kind in Subfigure::ALL {
        for (sequence, instance) in instances.iter().filter(|(_, row)| row.kind == kind) {
            let Some(entry) = entries.get(*sequence).copied() else {
                continue;
            };
            let connected = definitions
                .get(&instance.definition)
                .is_some_and(|definition| {
                    network_connectivity_valid(
                        &definition.connect_points,
                        &instance.connect_points,
                        global.global_table(),
                    )
                });
            let definition_decoded = decoded.contains(&instance.definition);
            if matches!(instance.fields, InstanceFields::Valid(_))
                && connected
                && definition_decoded
            {
                // Valid Type 408 instances projected into neutral occurrences need no
                // retained-unprojected loss. Type 420 and non-body Type 408 instances
                // remain native-only and keep their EntityRetainedUnprojected note.
                if !projected_instances.contains(sequence) {
                    losses.push(retained_note(entry));
                }
                decoded.insert(*sequence);
                continue;
            }
            rejections
                .entry(*sequence)
                .or_insert(if definition_decoded {
                    PlacementRejection::InvalidMetadata {
                        definition: instance.definition,
                    }
                } else {
                    PlacementRejection::InvalidDefinition
                });
            let name = kind.instance_name();
            match &instance.fields {
                InstanceFields::Unplaced(failure) if connected => push_entity_loss_needing(
                    losses,
                    entry,
                    failure.needs(),
                    failure.cause(),
                    format_args!("{name} placement is invalid: {failure}"),
                ),
                InstanceFields::Valid(_) if connected => push_entity_loss_needing(
                    losses,
                    entry,
                    Some(instance.definition),
                    Cause::Undecoded,
                    format_args!("{name} definition D{} is not decoded", instance.definition),
                ),
                _ => push_entity_loss(
                    losses,
                    entry,
                    Cause::Unreadable,
                    format_args!("{name} fields or connection list is invalid"),
                ),
            }
        }
    }
    Ok((rejections, root_occurrences))
}

#[derive(Default)]
struct NeutralSubfigureProjection {
    defs: BTreeSet<u32>,
    instances: BTreeSet<u32>,
    root_occurrences: Vec<OccurrenceId>,
}

/// Projects decoded, acyclic Type 308/408 subfigures whose definitions hold
/// bodies directly (Type 186), via sewn faces (Type 143/144), or transitively
/// through nested projected occurrences into neutral `ProductDefinition` and
/// `Occurrence` records.
fn project_neutral_subfigures(
    ir: &mut CadIr,
    sources: &Sources<'_>,
    definitions: &BTreeMap<u32, Definition>,
    instances: &BTreeMap<u32, Instance>,
    acyclic: &BTreeSet<u32>,
    losses: &mut Vec<LossNote>,
    ctx: &DecodeContext<'_>,
) -> Result<NeutralSubfigureProjection, CodecError> {
    let entries = sources.entries;
    let sequences = sources.sequences;
    let plain_decoded = |sequence: u32| {
        acyclic.contains(&sequence)
            && definitions
                .get(&sequence)
                .is_some_and(|def| def.kind == Subfigure::Plain)
    };

    // Map each decoded plain definition's direct body and face member sequences.
    let mut body_claims = BTreeMap::<u32, BTreeSet<u32>>::new();
    let mut face_claims = BTreeMap::<u32, BTreeSet<u32>>::new();
    for (&def_seq, def) in definitions {
        if !plain_decoded(def_seq) {
            continue;
        }
        for &member in &def.members {
            match entries.get(member).map(|entry| entry.entity_type) {
                Some(186) => {
                    body_claims.entry(member).or_default().insert(def_seq);
                }
                Some(143 | 144) => {
                    face_claims.entry(member).or_default().insert(def_seq);
                }
                _ => {}
            }
        }
    }

    // Build shell -> body lookup so sewn face bodies inherit a unique owning definition.
    let region_to_body = ir
        .geometry
        .regions
        .iter()
        .map(|region| (&region.id, &region.body))
        .collect::<BTreeMap<_, _>>();
    let shell_to_body = ir
        .geometry
        .shells
        .iter()
        .filter_map(|shell| {
            region_to_body
                .get(&shell.region)
                .map(|&body| (&shell.id, body))
        })
        .collect::<BTreeMap<&ShellId, &BodyId>>();
    let mut body_face_defs = BTreeMap::<&BodyId, BTreeSet<Option<u32>>>::new();
    for face in &ir.geometry.faces {
        let Some(&body_id) = shell_to_body.get(&face.shell) else {
            continue;
        };
        let owner = sequences
            .face(&face.id)
            .and_then(|seq| face_claims.get(&seq))
            .filter(|owners| owners.len() == 1)
            .and_then(|owners| owners.iter().next().copied());
        body_face_defs.entry(body_id).or_default().insert(owner);
    }

    let mut def_bodies = BTreeMap::<u32, Vec<BodyId>>::new();
    for body in &ir.geometry.bodies {
        let direct_owners = sequences
            .body(&body.id)
            .and_then(|seq| body_claims.get(&seq));
        let owner = match direct_owners {
            Some(owners) if owners.len() == 1 => owners.iter().next().copied(),
            Some(_) => None,
            None => body_face_defs
                .get(&body.id)
                .filter(|owners| owners.len() == 1)
                .and_then(|owners| owners.iter().next().copied())
                .flatten(),
        };
        if let Some(owner) = owner {
            def_bodies.entry(owner).or_default().push(body.id.clone());
        }
    }

    // Record every Type 308/320 member reference to each Type 408 instance, including
    // rejected parent definitions so their children are never promoted to root.
    let mut instance_parents = BTreeMap::<u32, Vec<u32>>::new();
    for (&def_seq, def) in definitions {
        for &member in &def.members {
            if entries
                .get(member)
                .is_some_and(|entry| entry.entity_type == 408)
            {
                instance_parents.entry(member).or_default().push(def_seq);
            }
        }
    }

    // Compute combined transforms for valid Type 408 instances referencing decoded
    // acyclic Type 308 definitions.
    let mut instance_transforms = BTreeMap::<u32, Transform>::new();
    for (&inst_seq, instance) in instances {
        if instance.kind != Subfigure::Plain || !plain_decoded(instance.definition) {
            continue;
        }
        let InstanceFields::Valid(local) = instance.fields else {
            continue;
        };
        let Some(def_transform) = definitions
            .get(&instance.definition)
            .and_then(|def| def.transform)
        else {
            continue;
        };
        if let Ok(combined) = local.compose(def_transform) {
            instance_transforms.insert(inst_seq, combined);
        }
    }

    // Fixed-point collect projected definitions: those with bodies directly or with
    // at least one uniquely owned child occurrence placing a projected definition.
    let mut projected_defs = def_bodies
        .iter()
        .filter(|(_, bodies)| !bodies.is_empty())
        .map(|(&def_seq, _)| def_seq)
        .collect::<BTreeSet<_>>();
    loop {
        let mut added = false;
        for (&def_seq, def) in definitions {
            if projected_defs.contains(&def_seq) || !plain_decoded(def_seq) {
                continue;
            }
            let has_projected_child = def.members.iter().any(|&member| {
                instance_parents
                    .get(&member)
                    .is_some_and(|parents| parents.as_slice() == [def_seq])
                    && instance_transforms.contains_key(&member)
                    && instances
                        .get(&member)
                        .is_some_and(|inst| projected_defs.contains(&inst.definition))
            });
            if has_projected_child {
                projected_defs.insert(def_seq);
                added = true;
            }
        }
        if !added {
            break;
        }
    }
    if projected_defs.is_empty() {
        return Ok(NeutralSubfigureProjection::default());
    }

    let mut projected_instances = BTreeSet::new();
    let mut def_occurrences = BTreeMap::<u32, Vec<OccurrenceId>>::new();
    let mut root_occurrences = Vec::new();
    for (&inst_seq, instance) in instances {
        if !projected_defs.contains(&instance.definition)
            || !instance_transforms.contains_key(&inst_seq)
        {
            continue;
        }
        let occ_id = crate::ids::occurrence(&crate::ids::Stem::directory(inst_seq));
        match instance_parents.get(&inst_seq).map(Vec::as_slice) {
            None | Some([]) => {
                projected_instances.insert(inst_seq);
                root_occurrences.push(occ_id);
            }
            Some([parent_seq]) if projected_defs.contains(parent_seq) => {
                projected_instances.insert(inst_seq);
            }
            _ => {}
        }
    }
    for &def_seq in &projected_defs {
        let Some(def) = definitions.get(&def_seq) else {
            continue;
        };
        let mut seen = BTreeSet::new();
        for &member in &def.members {
            if projected_instances.contains(&member)
                && instance_parents
                    .get(&member)
                    .is_some_and(|parents| parents.as_slice() == [def_seq])
                && seen.insert(member)
            {
                def_occurrences
                    .entry(def_seq)
                    .or_default()
                    .push(crate::ids::occurrence(&crate::ids::Stem::directory(member)));
            }
        }
    }

    for &def_seq in &projected_defs {
        ctx.charge_entities(1, "iges_product_definition")?;
        let Some(def) = definitions.get(&def_seq) else {
            continue;
        };
        let mut product = ProductDefinition::new(
            crate::ids::product_definition(&crate::ids::Stem::directory(def_seq)),
            Storage::Embedded,
        );
        product.source_name.clone_from(&def.name);
        product.bodies = def_bodies.remove(&def_seq).unwrap_or_default();
        product.occurrences = def_occurrences.remove(&def_seq).unwrap_or_default();
        ir.model.product_definitions.push(product);
    }
    for &inst_seq in &projected_instances {
        ctx.charge_entities(1, "iges_product_occurrence")?;
        let (Some(instance), Some(&transform)) =
            (instances.get(&inst_seq), instance_transforms.get(&inst_seq))
        else {
            continue;
        };
        let mut occurrence = Occurrence::new(
            crate::ids::occurrence(&crate::ids::Stem::directory(inst_seq)),
            crate::ids::product_definition(&crate::ids::Stem::directory(instance.definition)),
            Some(transform),
        );
        if let Some(entry) = entries.get(inst_seq) {
            if !entry.status.is_visible() {
                occurrence.visible = Some(false);
            }
            occurrence.name = sources.instance_name(entry, losses);
        }
        occurrence.native_ref = Some(entity_record(inst_seq));
        ir.model.occurrences.push(occurrence);
    }

    Ok(NeutralSubfigureProjection {
        defs: projected_defs,
        instances: projected_instances,
        root_occurrences,
    })
}

fn network_connect_points(
    record: &ParameterRecord,
    count_index: usize,
    entries: &crate::directory::SeqIndex<&DirectoryEntry>,
    global_table: GlobalTable,
) -> Option<Vec<Option<u32>>> {
    let count = record.count(count_index)?;
    let first_pointer_index = count_index.checked_add(1_usize)?;
    let end = first_pointer_index.checked_add(count)?;
    let mut points = Vec::new();
    for field in first_pointer_index..end {
        let value = if matches!(global_table, GlobalTable::V4_0) {
            record.integer(field)
        } else {
            record.integer_or(field, 0)
        };
        let value = value?;
        let point = if value == 0 {
            if matches!(global_table, GlobalTable::V4_0) {
                return None;
            }
            None
        } else {
            let target =
                stated_target(value, entries).filter(|target| target.entity_type == 132)?;
            Some(target.sequence)
        };

        points.push(point);
    }
    Some(points)
}

pub(super) fn network_connectivity_valid(
    definition: &[Option<u32>],
    instance: &[Option<u32>],
    global_table: GlobalTable,
) -> bool {
    let slots_match = definition
        .iter()
        .zip(instance)
        .all(|(definition, instance)| definition.is_some() || instance.is_none());
    definition.len() == instance.len()
        && slots_match
        && (!matches!(global_table, GlobalTable::V4_0)
            || (definition.iter().all(Option::is_some) && instance.iter().all(Option::is_some)))
}

/// How a Type 308 or Type 320 definition holds one member.
#[derive(Clone, Copy)]
enum Member {
    Held,
    NoncanonicalDepth {
        member: u32,
        child_definition: u32,
        child_depth: usize,
    },
    TooDeep(u32),
    Needed(u32),
}

/// Decodes the Type 308 or Type 320 definition `entry` whose members are
/// held as `members`, or charges its loss. Invalid own fields and a member
/// of a definition that is not shallower break the definition's rules. A
/// member that the projection does not hold makes the definition a
/// dependent of that member.
fn settle_definition(
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
    decoded: &mut BTreeSet<u32>,
    entry: &DirectoryEntry,
    definition: &Definition,
    members: &[Member],
    kind: Subfigure,
) {
    let kind = kind.name();
    let too_deep = members.iter().find_map(|member| match member {
        Member::TooDeep(sequence) => Some(*sequence),
        Member::Held | Member::NoncanonicalDepth { .. } | Member::Needed(_) => None,
    });
    if !definition.fields_valid {
        push_entity_loss(
            losses,
            entry,
            Cause::Unreadable,
            format_args!("{kind} definition fields or nesting depth is invalid"),
        );
        return;
    }
    if let Some(sequence) = too_deep {
        push_entity_loss(
            losses,
            entry,
            Cause::Unreadable,
            format_args!(
                "{kind} definition member D{sequence} places a definition whose depth is not \
                 below this definition's depth"
            ),
        );
        return;
    }
    let needed = members
        .iter()
        .filter_map(|member| match member {
            Member::Needed(sequence) => Some(*sequence),
            Member::Held | Member::NoncanonicalDepth { .. } | Member::TooDeep(_) => None,
        })
        .collect::<Vec<_>>();
    if needed.is_empty() {
        if definition.noncanonical_use_flag {
            push_attributed_loss(
                losses,
                entry,
                IgesLossCode::DirectoryMetadataNoncanonical,
                format_args!(
                    "Directory D{} Type 308 entity-use flag is not definition; subfigure \
                     definition retained",
                    entry.sequence
                ),
            );
        }
        for member in members {
            if let Member::NoncanonicalDepth {
                member,
                child_definition,
                child_depth,
            } = member
            {
                push_attributed_loss(
                    losses,
                    entry,
                    IgesLossCode::DirectoryMetadataNoncanonical,
                    format_args!(
                        "Directory D{} Type 308 nesting depth {} is not greater than child \
                         definition D{child_definition} (via D{member}) depth {child_depth}; \
                         acyclic subfigure definition retained",
                        entry.sequence, definition.depth
                    ),
                );
            }
        }
        decoded.insert(entry.sequence);
        return;
    }
    for sequence in needed {
        push_entity_loss_needing(
            losses,
            entry,
            Some(sequence),
            Cause::Undecoded,
            format_args!("{kind} definition member D{sequence} is not decoded"),
        );
    }
}

/// The `count` member pointers of a Type 308 or Type 320 definition, each a
/// positive odd Directory sequence. A member that the projection does not
/// hold makes the definition a dependent of that member.
pub(crate) fn definition_member_pointers(
    record: &ParameterRecord,
    count: usize,
) -> impl Iterator<Item = Option<u32>> + '_ {
    (0..count).map(|index| {
        index
            .checked_add(4_usize)
            .and_then(|field| pointer(record, field))
    })
}

fn definition_members(record: &ParameterRecord, count: usize) -> Option<Vec<u32>> {
    definition_member_pointers(record, count).collect()
}
