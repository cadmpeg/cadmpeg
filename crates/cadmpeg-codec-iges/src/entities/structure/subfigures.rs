// SPDX-License-Identifier: Apache-2.0
//! Subfigures: the definitions of Type 308 and the instances of Type 408, and
//! with connect points the definitions of Type 320 and the instances of Type
//! 420.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::part::Cause;

use super::super::{pointer, push_entity_loss, push_entity_loss_needing};
use super::{
    placement_affine, subfigure_definition_directory_fields_valid,
    subfigure_definition_label_display_valid, subfigure_definition_transform_valid,
    PlacementFailure, PlacementRejection,
};
use crate::directory::DirectoryEntry;
use crate::global::{GlobalTable, ProjectedGlobal};
use crate::parameter::ParameterRecord;

/// The two kinds of subfigure.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Subfigure {
    Plain,
    /// With a type flag, a reference designator and connect points.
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

/// The lookups that [`project`] reads.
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
}

struct Instance {
    kind: Subfigure,
    definition: u32,
    connect_points: Vec<Option<u32>>,
    fields: InstanceFields,
}

/// The own fields of an instance whose definition was read.
enum InstanceFields {
    Valid,
    /// A type flag, designator or display template breaks its rule.
    Damaged,
    Unplaced(PlacementFailure),
}

/// The fields that a network subfigure adds.
struct NetworkFields {
    /// Whether the type flag, the reference designator and the display
    /// template follow their rules.
    valid: bool,
    /// The connect points, `None` where the record does not hold the list.
    connect_points: Option<Vec<Option<u32>>>,
}

impl<'a> Sources<'a> {
    fn entries_of(&self, entity_type: i64) -> impl Iterator<Item = &'a DirectoryEntry> {
        self.directory
            .iter()
            .filter(move |entry| entry.entity_type == entity_type && entry.form == 0)
    }

    /// The network fields of `record` from the parameter `start`, the type
    /// flag. A definition states its flag and an instance defaults it. A plain
    /// subfigure has none of the fields.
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
                || u32::try_from(value)
                    .ok()
                    .and_then(|sequence| self.entries.get(&sequence))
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

    /// The definition that `entry` states, or the text of its loss.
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
        let fields_valid = record.string(2).is_some_and(|name| !name.is_empty())
            && network.valid
            && subfigure_definition_directory_fields_valid(entry, self.global.global_table())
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
        }))
    }
}

/// Decodes the subfigure definitions and instances of the file, or charges
/// their losses. Returns why the instances that are not placed are not.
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
                global.length_factor_mm(),
                global.real_precision(),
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

    // How a definition of depth `depth` holds its member `member`.
    let member = |member: u32, depth: usize| {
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
            Some(child) if child.depth >= depth => Member::TooDeep(member),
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
                .map(|sequence| member(*sequence, definition.depth))
                .collect::<Vec<_>>();
            settle_definition(
                losses,
                decoded,
                entries[sequence],
                definition.fields_valid,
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
            let sequence = u32::try_from(value).ok().filter(|sequence| {
                sequence % 2 == 1
                    && entries
                        .get(sequence)
                        .is_some_and(|entry| entry.entity_type == 132)
            })?;
            Some(sequence)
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
    /// The member is not an instance, or it is a decodable instance of a
    /// shallower definition.
    Held,
    /// The member instance places a definition whose depth is not below the
    /// containing definition's depth.
    TooDeep(u32),
    /// The member has no decodable instance in the projection.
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
    fields_valid: bool,
    members: &[Member],
    kind: Subfigure,
) {
    let kind = kind.name();
    let too_deep = members.iter().find_map(|member| match member {
        Member::TooDeep(sequence) => Some(*sequence),
        Member::Held | Member::Needed(_) => None,
    });
    if !fields_valid {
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
            Member::Held | Member::TooDeep(_) => None,
        })
        .collect::<Vec<_>>();
    if needed.is_empty() {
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
fn definition_members(record: &ParameterRecord, count: usize) -> Option<Vec<u32>> {
    let mut members = Vec::new();
    for index in 0..count {
        let sequence = record
            .integer(4 + index)
            .and_then(|value| u32::try_from(value).ok())
            .filter(|sequence| sequence % 2 == 1)?;
        members.push(sequence);
    }
    Some(members)
}
