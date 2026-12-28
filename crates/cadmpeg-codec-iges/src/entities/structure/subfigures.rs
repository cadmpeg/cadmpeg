// SPDX-License-Identifier: Apache-2.0
//! Subfigures: the definitions of Type 308 and the instances of Type 408, and
//! with connect points the definitions of Type 320 and the instances of Type
//! 420.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::part::Cause;

use super::super::{pointer, push_attributed_loss, push_entity_loss, push_entity_loss_needing};
use super::{
    placement_affine, subfigure_definition_directory_fields,
    subfigure_definition_label_display_valid, subfigure_definition_transform_valid,
    PlacementFailure, PlacementRejection, SubfigureDirectoryFields,
};
use crate::directory::{stated_target, DirectoryEntry};
use crate::global::{GlobalTable, ProjectedGlobal};
use crate::loss::IgesLossCode;
use crate::parameter::ParameterRecord;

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
    pub(super) entries: &'a BTreeMap<u32, &'a DirectoryEntry>,
    pub(super) records: &'a BTreeMap<u32, &'a ParameterRecord>,
    pub(super) global: &'a ProjectedGlobal,
}

struct Definition {
    kind: Subfigure,
    depth: usize,
    members: Vec<u32>,
    connect_points: Vec<Option<u32>>,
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
    Valid,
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
        let display_valid = record.integer_or(start + 2, 0).is_some_and(|value| {
            value == 0
                || stated_target(value, self.entries)
                    .is_some_and(|target| target.entity_type == 312)
        });
        NetworkFields {
            valid: flag.is_some_and(|value| matches!(value, 0..=2))
                && record.string_or_empty(start + 1).is_some()
                && display_valid,
            connect_points: network_connect_points(
                record,
                start + 3,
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
        let start = 4 + count;
        let network = self.network_fields(kind, record, start, record.integer(start));
        let Some(connect_points) = network.connect_points else {
            return Ok(Err("network definition connect-point count is invalid"));
        };
        let directory_fields =
            subfigure_definition_directory_fields(entry, self.global.global_table());
        let fields_valid = record.string(2).is_some_and(|name| !name.is_empty())
            && network.valid
            && directory_fields != SubfigureDirectoryFields::Invalid
            && subfigure_definition_label_display_valid(entry, self.entries)
            && subfigure_definition_transform_valid(
                entry,
                self.entries,
                self.records,
                self.global,
                ctx,
            )?;
        Ok(Ok(Definition {
            kind,
            depth,
            members,
            connect_points,
            fields_valid,
            noncanonical_use_flag: directory_fields
                == SubfigureDirectoryFields::NoncanonicalUseFlag,
        }))
    }
}

pub(super) fn project(
    sources: &Sources<'_>,
    decoded: &mut BTreeSet<u32>,
    losses: &mut Vec<LossNote>,
    ctx: &DecodeContext<'_>,
) -> Result<BTreeMap<u32, PlacementRejection>, CodecError> {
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
            let placement = match placement_affine(
                entry,
                record,
                entries,
                sources.records,
                global.matrix_context(),
                ctx,
            ) {
                Ok(_) => None,
                Err(error) => Some(error.non_resource()?),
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
                                .get(target)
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
            let fields = match placement {
                _ if !network.valid => InstanceFields::Damaged,
                Some(failure) => InstanceFields::Unplaced(failure),
                None => InstanceFields::Valid,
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

    let member = |owner: u32, member: u32, depth: usize, kind: Subfigure| {
        let Some(member_entry) = entries.get(&member) else {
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
                    && matches!(instance.fields, InstanceFields::Valid)
                    && !definition_reaches_cycle(owner, &definitions, &instances)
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
                if child.fields_valid && matches!(instance.fields, InstanceFields::Valid) =>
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
            settle_definition(
                losses,
                decoded,
                entries[sequence],
                definition,
                &members,
                kind,
            );
        }
        for (sequence, instance) in instances.iter().filter(|(_, row)| row.kind == kind) {
            let entry = entries[sequence];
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
            if matches!(instance.fields, InstanceFields::Valid) && connected && definition_decoded {
                // Keep valid Type 408/420 instances in `decoded` so native occurrence
                // expansion runs, while charging EntityRetainedUnprojected because
                // no neutral product occurrence is emitted.
                push_attributed_loss(
                    losses,
                    entry,
                    IgesLossCode::EntityRetainedUnprojected,
                    format_args!(
                        "IGES entity type {} form {} retained without neutral projection",
                        entry.entity_type, entry.form
                    ),
                );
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
                InstanceFields::Valid if connected => push_entity_loss_needing(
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
    Ok(rejections)
}

fn network_connect_points(
    record: &ParameterRecord,
    count_index: usize,
    entries: &BTreeMap<u32, &DirectoryEntry>,
    global_table: GlobalTable,
) -> Option<Vec<Option<u32>>> {
    let count = record.count(count_index)?;
    let first_pointer_index = count_index + 1;
    let mut points = Vec::new();
    for index in 0..count {
        let value = if matches!(global_table, GlobalTable::V4_0) {
            record.integer(first_pointer_index + index)
        } else {
            record.integer_or(first_pointer_index + index, 0)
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

fn definition_reaches_cycle(
    start: u32,
    definitions: &BTreeMap<u32, Definition>,
    instances: &BTreeMap<u32, Instance>,
) -> bool {
    fn dfs(
        current: u32,
        definitions: &BTreeMap<u32, Definition>,
        instances: &BTreeMap<u32, Instance>,
        visiting: &mut BTreeSet<u32>,
        visited: &mut BTreeSet<u32>,
    ) -> bool {
        if !visiting.insert(current) {
            return true;
        }
        if let Some(definition) = definitions.get(&current) {
            for &member in &definition.members {
                if let Some(instance) = instances.get(&member) {
                    let next = instance.definition;
                    if visiting.contains(&next)
                        || (!visited.contains(&next)
                            && dfs(next, definitions, instances, visiting, visited))
                    {
                        return true;
                    }
                }
            }
        }
        visiting.remove(&current);
        visited.insert(current);
        false
    }

    let mut visiting = BTreeSet::new();
    let mut visited = BTreeSet::new();
    dfs(start, definitions, instances, &mut visiting, &mut visited)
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
    (0..count).map(|index| pointer(record, 4 + index))
}

fn definition_members(record: &ParameterRecord, count: usize) -> Option<Vec<u32>> {
    definition_member_pointers(record, count).collect()
}
