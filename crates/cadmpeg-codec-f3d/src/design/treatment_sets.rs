// SPDX-License-Identifier: Apache-2.0
//! The sets of fillets and chamfers, as the records of a scope store them.

use std::collections::{HashMap, HashSet};

use cadmpeg_ir::design::parameter::DesignParameter;
use cadmpeg_ir::design::units::Quantity;

use crate::design::decode::operands::fillets::{
    fillet_edge_and_face_groups, reference_order_sets, TableEntry, TableSet,
};
use crate::design::decode::scopes::chamfer_set::{ANGLE_KINDS, DISTANCE_KINDS};
use cadmpeg_f3d_native::records::feature::chamfer_set::{
    DesignChamferScope, DesignChamferSet, DesignChamferSetSpec,
};
use cadmpeg_f3d_native::records::feature::fillet_set::{
    DesignFilletScope, DesignFilletSet, DesignFilletSetLaw,
};
use cadmpeg_f3d_native::records::feature::fixed_parameters::{
    DesignFixedChamferDistance, DesignFixedChamferParameters, DesignFixedFilletGroup,
    DesignFixedFilletLaw, DesignFixedFilletScalar,
};
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup;
use cadmpeg_f3d_native::records::topology::extrude_selection::DesignOperandRole;
use cadmpeg_f3d_native::records::topology::fillet::{
    DesignFilletRadiusGroup, DesignFilletRadiusLaw,
};

type Group = DesignConstructionOperandGroup;

#[derive(Clone, Copy)]
pub(crate) enum Scalar<'a> {
    Owner(u32),
    Lane { record: u32, value: f64 },
    Parameter(&'a DesignParameter),
}

pub(crate) trait Records<'a> {
    /// The operand groups that have members, in reference order.
    fn groups(&self) -> Vec<&'a Group>;

    /// The records of the reference table of the scope, in stored order.
    fn reference_table(&self) -> Vec<u32>;

    /// The groups whose law the owners give, in order.
    fn radius_groups(&self) -> Vec<&'a DesignFilletRadiusGroup>;

    /// The owner record whose parameter is at `parameter`.
    fn owner(&self, parameter: u32) -> Option<u32>;

    /// The record that states `scalar` for the scope: its scalar owner or its
    /// lane.
    fn scalar_record(&self, scalar: Scalar<'a>) -> Option<u32>;

    /// Whether the operand at `record` is an edge recipe.
    fn is_edge(&self, record: u32) -> bool;

    /// The scalars of `quantity` with a stored role of `roles`, in the order of
    /// their owner records.
    fn ordered(&self, roles: &[&str], quantity: Quantity) -> Vec<Scalar<'a>>;
}

#[derive(Clone)]
pub(crate) enum Law<S> {
    Radius(S),
    Chord(S),
    Offsets { stored: [S; 2], reversed: bool },
    Variable { ends: [S; 2], middle: Vec<[S; 2]> },
    Unread,
}

pub(crate) struct Round<'a> {
    pub(crate) group: Option<&'a Group>,
    pub(crate) law: Law<Scalar<'a>>,
    pub(crate) weight: Option<Scalar<'a>>,
    /// Whether the reference table pairs the set with a weight that another set
    /// has.
    pub(crate) is_weight_taken: bool,
    pub(crate) stored: Option<&'a DesignFilletSet>,
}

pub(crate) fn rounds<'a>(
    stored: &'a DesignFilletScope,
    records: &impl Records<'a>,
) -> Vec<Round<'a>> {
    let groups = records.groups();
    let mut rounds = stored
        .sets
        .iter()
        .flat_map(|list| &list.sets)
        .map(|set| Round {
            group: groups
                .iter()
                .copied()
                .find(|group| group.record_index == set.group_record_index),
            law: set_law(set),
            weight: set.tangency_weight_owner_record_index.map(Scalar::Owner),
            is_weight_taken: false,
            stored: Some(set),
        })
        .collect::<Vec<_>>();
    if rounds.iter().any(|round| {
        round
            .stored
            .is_some_and(DesignFilletSet::is_unweighted_constant)
    }) {
        let table = table_sets(records)
            .into_iter()
            .filter_map(|(group, radius, weight)| Some(((group.record_index, radius), weight?)))
            .collect::<HashMap<_, _>>();
        let mut taken = rounds
            .iter()
            .filter_map(|round| round.stored?.tangency_weight_owner_record_index)
            .collect::<HashSet<_>>();
        for round in &mut rounds {
            let set = round.stored.filter(|set| set.is_unweighted_constant());
            if let Some(weight) = set.and_then(|set| paired_weight(set, &table)) {
                round.is_weight_taken = !taken.insert(weight);
                round.weight = (!round.is_weight_taken).then_some(Scalar::Owner(weight));
            }
        }
    }
    if rounds.iter().all(|round| {
        round
            .stored
            .is_some_and(DesignFilletSet::is_unweighted_constant)
    }) {
        let paired = rounds
            .iter()
            .filter_map(|round| records.scalar_record(round.weight?))
            .collect::<HashSet<_>>();
        let mut weights = records.ordered(&["TangencyWeight"], Quantity::REAL);
        weights.retain(|weight| {
            let record = records.scalar_record(*weight);
            record.is_none_or(|record| !paired.contains(&record))
        });
        let mut order = (0..rounds.len())
            .filter(|index| rounds[*index].weight.is_none())
            .collect::<Vec<_>>();
        if weights.len() == order.len() {
            order.sort_by_key(|index| {
                rounds[*index]
                    .group
                    .map(|group| group.scope_reference_ordinal)
            });
            for (index, weight) in order.into_iter().zip(weights) {
                rounds[index].weight = Some(weight);
            }
        }
    }
    for assignment in records.radius_groups() {
        let group = groups
            .iter()
            .copied()
            .find(|group| group.record_index == assignment.group_record_index);
        if !held(&rounds, group) {
            rounds.extend(assigned(assignment, group, records));
        }
    }
    if rounds.is_empty() {
        let lanes = stored.fixed.as_ref().map(|fixed| fixed.groups.as_slice());
        rounds = match (lanes, groups.as_slice()) {
            (Some(lanes), _) => lane_rounds(lanes, &groups, records),
            (None, []) => vec![by_role(None, records)],
            (None, [group]) => vec![by_role(Some(group), records)],
            (None, _) => Vec::new(),
        };
    }
    for group in groups {
        if !held(&rounds, Some(group)) {
            rounds.push(Round {
                group: Some(group),
                law: Law::Unread,
                weight: None,
                is_weight_taken: false,
                stored: None,
            });
        }
    }
    rounds
}

/// The constant sets that the reference table of the scope states by the order
/// of its entries, with the owner records of their parameters.
fn table_sets<'a>(records: &impl Records<'a>) -> Vec<TableSet<'a, u32>> {
    let owners = |roles: &[&str], quantity| {
        let scalars = records.ordered(roles, quantity);
        let owners = scalars
            .into_iter()
            .filter_map(|scalar| records.scalar_record(scalar));
        owners.collect::<HashSet<_>>()
    };
    let groups = records.groups();
    let groups = groups
        .into_iter()
        .map(|group| (group.record_index, group))
        .collect::<HashMap<_, _>>();
    let weights = owners(&["TangencyWeight"], Quantity::REAL);
    let radii = owners(&["Radius", "radius"], Quantity::LENGTH);
    let entries = records.reference_table().into_iter().filter_map(|record| {
        if let Some(group) = groups.get(&record) {
            return Some(TableEntry::Group(group));
        }
        records.scalar_record(Scalar::Owner(record))?;
        Some(if weights.contains(&record) {
            TableEntry::Weight(record)
        } else if radii.contains(&record) {
            TableEntry::Radius(record)
        } else {
            TableEntry::Other
        })
    });
    reference_order_sets(entries).unwrap_or_default()
}

/// The weight that `table` pairs with the edge group and the radius of a set
/// that names none.
fn paired_weight(set: &DesignFilletSet, table: &HashMap<(u32, u32), u32>) -> Option<u32> {
    let DesignFilletSetLaw::Constant {
        radius_owner_record_index,
    } = &set.law
    else {
        return None;
    };
    let key = (set.group_record_index, *radius_owner_record_index);
    table.get(&key).copied()
}

fn held(rounds: &[Round<'_>], group: Option<&Group>) -> bool {
    group.is_some_and(|group| {
        rounds.iter().any(|round| {
            round
                .group
                .is_some_and(|other| other.record_index == group.record_index)
        })
    })
}

fn set_law<'a>(set: &DesignFilletSet) -> Law<Scalar<'a>> {
    match &set.law {
        DesignFilletSetLaw::Constant {
            radius_owner_record_index,
        } => Law::Radius(Scalar::Owner(*radius_owner_record_index)),
        DesignFilletSetLaw::Chordal {
            chord_length_owner_record_index,
        } => Law::Chord(Scalar::Owner(*chord_length_owner_record_index)),
        DesignFilletSetLaw::Asymmetric {
            offset_one_owner_record_index,
            offset_two_owner_record_index,
            reversed,
        } => Law::Offsets {
            stored: [
                *offset_one_owner_record_index,
                *offset_two_owner_record_index,
            ]
            .map(Scalar::Owner),
            reversed: *reversed,
        },
        DesignFilletSetLaw::Variable {
            start_radius_owner_record_index,
            end_radius_owner_record_index,
            middle,
        } => Law::Variable {
            ends: [
                *start_radius_owner_record_index,
                *end_radius_owner_record_index,
            ]
            .map(Scalar::Owner),
            middle: middle
                .iter()
                .map(|station| {
                    [
                        station.radius_owner_record_index,
                        station.position_owner_record_index,
                    ]
                    .map(Scalar::Owner)
                })
                .collect(),
        },
    }
}

fn assigned<'a>(
    assignment: &DesignFilletRadiusGroup,
    group: Option<&'a Group>,
    records: &impl Records<'a>,
) -> Option<Round<'a>> {
    let owner = |parameter: u32| records.owner(parameter).map(Scalar::Owner);
    let law = match &assignment.law {
        DesignFilletRadiusLaw::Constant {
            radius_parameter_record_index,
        } => Law::Radius(owner(*radius_parameter_record_index)?),
        DesignFilletRadiusLaw::Chordal {
            chord_length_parameter_record_index,
        } => Law::Chord(owner(*chord_length_parameter_record_index)?),
        DesignFilletRadiusLaw::Asymmetric {
            offset_one_parameter_record_index,
            offset_two_parameter_record_index,
        } => Law::Offsets {
            stored: [
                owner(*offset_one_parameter_record_index)?,
                owner(*offset_two_parameter_record_index)?,
            ],
            reversed: false,
        },
        DesignFilletRadiusLaw::Variable {
            start_radius_parameter_record_index,
            end_radius_parameter_record_index,
            middle,
        } => Law::Variable {
            ends: [
                owner(*start_radius_parameter_record_index)?,
                owner(*end_radius_parameter_record_index)?,
            ],
            middle: middle
                .iter()
                .map(|station| {
                    Some([
                        owner(station.radius_parameter_record_index)?,
                        owner(station.parameter_record_index)?,
                    ])
                })
                .collect::<Option<_>>()?,
        },
    };
    Some(Round {
        group,
        law,
        weight: assignment
            .tangency_weight_parameter_record_index
            .and_then(owner),
        is_weight_taken: false,
        stored: None,
    })
}

pub(crate) fn lane_groups<'a>(
    lanes: usize,
    groups: &[&'a Group],
    is_edge: impl Fn(u32) -> bool,
) -> Option<Vec<(usize, &'a Group)>> {
    if lanes == 1 {
        if let [group] = groups {
            return Some(vec![(0, *group)]);
        }
        if let Some(pair) = fillet_edge_and_face_groups(groups) {
            return Some(pair.map(|group| (0, group)).to_vec());
        }
    }
    let edges = groups
        .iter()
        .copied()
        .filter(|group| group.members().iter().all(|member| is_edge(member.value)))
        .enumerate()
        .collect::<Vec<_>>();
    (edges.len() == lanes).then_some(edges)
}

fn lane_rounds<'a>(
    lanes: &'a [DesignFixedFilletGroup],
    groups: &[&'a Group],
    records: &impl Records<'a>,
) -> Vec<Round<'a>> {
    let pairs = match lane_groups(lanes.len(), groups, |record| records.is_edge(record)) {
        Some(pairs) => pairs
            .into_iter()
            .map(|(ordinal, group)| (&lanes[ordinal], Some(group)))
            .collect(),
        None => lanes.iter().map(|lane| (lane, None)).collect::<Vec<_>>(),
    };
    let lane = |scalar: &DesignFixedFilletScalar| Scalar::Lane {
        record: scalar.record_index,
        value: scalar.value.get(),
    };
    pairs
        .into_iter()
        .map(|(stored, group)| Round {
            group,
            law: match stored.law() {
                DesignFixedFilletLaw::Constant(radius) => Law::Radius(lane(radius)),
                DesignFixedFilletLaw::Variable {
                    start,
                    end,
                    intermediate,
                } => Law::Variable {
                    ends: [lane(start), lane(end)],
                    middle: intermediate
                        .iter()
                        .map(|station| [lane(&station.radius), lane(&station.parameter)])
                        .collect(),
                },
            },
            weight: stored.tangency_weight().map(lane),
            is_weight_taken: false,
            stored: None,
        })
        .collect()
}

fn by_role<'a>(group: Option<&'a Group>, records: &impl Records<'a>) -> Round<'a> {
    let weight = records.ordered(&["TangencyWeight"], Quantity::REAL);
    Round {
        group,
        law: law_of_roles(|roles, quantity| records.ordered(roles, quantity)),
        weight: match weight.as_slice() {
            [weight] => Some(*weight),
            _ => None,
        },
        is_weight_taken: false,
        stored: None,
    }
}

pub(crate) fn law_of_roles<S: Copy>(ordered: impl Fn(&[&str], Quantity) -> Vec<S>) -> Law<S> {
    let radius = ordered(&["Radius", "radius"], Quantity::LENGTH);
    let chord = ordered(&["ChordLen"], Quantity::LENGTH);
    let offsets = ["EdgeOffset1", "EdgeOffset2"].map(|role| ordered(&[role], Quantity::LENGTH));
    let ends = ["StartRadius", "EndRadius"].map(|role| ordered(&[role], Quantity::LENGTH));
    let radii = ordered(&["MidRadius"], Quantity::LENGTH);
    let positions = ordered(&["MidParams"], Quantity::REAL);
    match (
        radius.as_slice(),
        chord.as_slice(),
        [offsets[0].as_slice(), offsets[1].as_slice()],
        [ends[0].as_slice(), ends[1].as_slice()],
    ) {
        (&[radius], [], [[], []], [[], []]) => Law::Radius(radius),
        ([], &[chord], [[], []], [[], []]) => Law::Chord(chord),
        ([], [], [&[first], &[second]], [[], []]) => Law::Offsets {
            stored: [first, second],
            reversed: false,
        },
        ([], [], [[], []], [&[start], &[end]]) if radii.len() == positions.len() => Law::Variable {
            ends: [start, end],
            middle: radii
                .into_iter()
                .zip(positions)
                .map(|(radius, position)| [radius, position])
                .collect(),
        },
        _ => Law::Unread,
    }
}

#[derive(Clone, Copy)]
pub(crate) enum Bevel<'a> {
    Distance(Scalar<'a>),
    Distances([Scalar<'a>; 2]),
    DistanceAngle([Scalar<'a>; 2]),
    Unread,
}

impl<'a> Bevel<'a> {
    fn in_lanes(self, lanes: &[Scalar<'a>]) -> Self {
        let lane = |scalar: Scalar<'a>| match scalar {
            Scalar::Owner(owner) => lanes
                .iter()
                .copied()
                .find(|lane| matches!(lane, Scalar::Lane { record, .. } if *record == owner))
                .unwrap_or(scalar),
            Scalar::Lane { .. } | Scalar::Parameter(_) => scalar,
        };
        match self {
            Self::Distance(distance) => Self::Distance(lane(distance)),
            Self::Distances(distances) => Self::Distances(distances.map(lane)),
            Self::DistanceAngle(scalars) => Self::DistanceAngle(scalars.map(lane)),
            Self::Unread => Self::Unread,
        }
    }

    fn scalars(&self) -> &[Scalar<'a>] {
        match self {
            Self::Distance(distance) => std::slice::from_ref(distance),
            Self::Distances(scalars) | Self::DistanceAngle(scalars) => scalars,
            Self::Unread => &[],
        }
    }

    fn admits(&self, other: &Self) -> bool {
        matches!(
            (self, other),
            (Self::Distance(_) | Self::Unread, Self::Distance(_))
                | (Self::Distances(_) | Self::Unread, Self::Distances(_))
                | (
                    Self::DistanceAngle(_) | Self::Unread,
                    Self::DistanceAngle(_)
                )
        )
    }

    pub(crate) fn is_stated(&self, records: &impl Records<'a>) -> bool {
        self.scalars()
            .iter()
            .any(|scalar| records.scalar_record(*scalar).is_some())
    }

    pub(crate) fn is_fixed(&self) -> bool {
        self.scalars()
            .iter()
            .any(|scalar| matches!(scalar, Scalar::Lane { .. }))
    }
}

#[derive(Clone, Copy)]
pub(crate) struct BevelSet<'a> {
    pub(crate) group: Option<&'a Group>,
    pub(crate) bevel: Bevel<'a>,
    pub(crate) chain: Option<bool>,
    pub(crate) reversed: Option<bool>,
    pub(crate) shared: bool,
    pub(crate) entry_count: Option<u32>,
    pub(crate) unlisted: bool,
}

impl<'a> BevelSet<'a> {
    fn new(group: Option<&'a Group>, bevel: Bevel<'a>) -> Self {
        Self {
            group,
            bevel,
            chain: None,
            reversed: None,
            shared: false,
            entry_count: None,
            unlisted: false,
        }
    }
}

pub(crate) fn bevels<'a>(
    stored: &DesignChamferScope,
    records: &impl Records<'a>,
) -> Vec<BevelSet<'a>> {
    let groups = records
        .groups()
        .into_iter()
        .filter(|group| group.extrude_role().is_none())
        .collect::<Vec<_>>();
    match (&stored.sets, &stored.fixed) {
        (Some(list), None) => completed(
            listed(&list.sets, &groups),
            &[],
            &paired(&by_order(records), &groups),
            records,
        ),
        (Some(list), Some(fixed)) => {
            let lanes = fixed
                .lanes()
                .into_iter()
                .flatten()
                .map(lane)
                .collect::<Vec<_>>();
            completed(
                listed(&list.sets, &groups),
                &lanes,
                &paired(&[fixed_bevel(fixed)], &groups),
                records,
            )
        }
        (None, Some(fixed)) => unreversed(stored, paired(&[fixed_bevel(fixed)], &groups)),
        (None, None) => unreversed(stored, paired(&by_order(records), &groups)),
    }
}

fn unreversed<'a>(stored: &DesignChamferScope, mut sets: Vec<BevelSet<'a>>) -> Vec<BevelSet<'a>> {
    if stored.specification.is_some() {
        for set in &mut sets {
            set.reversed = Some(false);
        }
    }
    sets
}

fn lane<'a>(lane: &DesignFixedChamferDistance) -> Scalar<'a> {
    Scalar::Lane {
        record: lane.record_index,
        value: lane.value.get(),
    }
}

fn fixed_bevel<'a>(fixed: &DesignFixedChamferParameters) -> Bevel<'a> {
    match fixed {
        DesignFixedChamferParameters::EqualDistance { distance } => Bevel::Distance(lane(distance)),
        DesignFixedChamferParameters::TwoDistances { first, second } => {
            Bevel::Distances([lane(first), lane(second)])
        }
        DesignFixedChamferParameters::DistanceAngle { distance, angle } => {
            Bevel::DistanceAngle([lane(distance), lane(angle)])
        }
        DesignFixedChamferParameters::Unnamed { .. } => Bevel::Unread,
    }
}

fn completed<'a>(
    mut sets: Vec<BevelSet<'a>>,
    lanes: &[Scalar<'a>],
    unlisted: &[BevelSet<'a>],
    records: &impl Records<'a>,
) -> Vec<BevelSet<'a>> {
    let stated = |bevel: &Bevel<'a>| {
        let scalars = bevel.scalars().iter();
        scalars
            .map(|scalar| records.scalar_record(*scalar))
            .collect::<Vec<_>>()
    };
    let mut named = HashSet::new();
    for set in &mut sets {
        set.bevel = set.bevel.in_lanes(lanes);
        named.extend(stated(&set.bevel).into_iter().flatten());
    }
    for set in &mut sets {
        let own = stated(&set.bevel);
        if !own.is_empty() && own.iter().all(Option::is_some) {
            continue;
        }
        let record = set.group.map(|group| group.record_index);
        let other = unlisted.iter().find(|other| {
            other.group.map(|group| group.record_index) == record
                && set.bevel.admits(&other.bevel)
                && stated(&other.bevel)
                    .into_iter()
                    .enumerate()
                    .all(|(slot, record)| match own.get(slot).copied().flatten() {
                        Some(own) => record == Some(own),
                        None => {
                            other.shared || record.is_none_or(|record| !named.contains(&record))
                        }
                    })
        });
        if let Some(other) = other {
            set.bevel = other.bevel;
            set.shared |= other.shared;
            set.unlisted = true;
        }
    }
    sets
}

fn listed<'a>(stored: &[DesignChamferSet], groups: &[&'a Group]) -> Vec<BevelSet<'a>> {
    let mut sets = Vec::new();
    for set in stored {
        let bevel = match set.spec {
            DesignChamferSetSpec::EqualDistance {
                distance_owner_record_index,
            } => Bevel::Distance(Scalar::Owner(distance_owner_record_index)),
            DesignChamferSetSpec::TwoDistances {
                first_owner_record_index,
                second_owner_record_index,
            } => Bevel::Distances(
                [first_owner_record_index, second_owner_record_index].map(Scalar::Owner),
            ),
            DesignChamferSetSpec::DistanceAngle {
                distance_owner_record_index,
                angle_owner_record_index,
            } => Bevel::DistanceAngle(
                [distance_owner_record_index, angle_owner_record_index].map(Scalar::Owner),
            ),
        };
        let named = groups
            .iter()
            .copied()
            .find(|group| Some(group.record_index) == set.group());
        let named = BevelSet {
            group: named,
            bevel,
            chain: Some(set.tangent_chain),
            reversed: set.distance_reversed,
            shared: false,
            entry_count: (set.entry_count != 0).then_some(set.entry_count),
            unlisted: false,
        };
        let faces = groups.iter().filter(|group| {
            set.group_record_index
                .is_some_and(|edges| edges != group.record_index)
                && (set.face_group_record_index == Some(group.record_index)
                    || stored.len() == 1 && group.role() == DesignOperandRole::ROLE_0X10)
        });
        let first = sets.len();
        sets.push(named);
        sets.extend(faces.map(|group| BevelSet {
            group: Some(group),
            ..named
        }));
        if sets.len() - first > 1 {
            sets[first..].iter_mut().for_each(|set| set.shared = true);
        }
    }
    for group in groups {
        let held = |set: &BevelSet<'_>| {
            set.group
                .is_some_and(|held| held.record_index == group.record_index)
        };
        if !sets.iter().any(held) {
            sets.push(BevelSet::new(Some(group), Bevel::Unread));
        }
    }
    sets
}

fn paired<'a>(bevels: &[Bevel<'a>], groups: &[&'a Group]) -> Vec<BevelSet<'a>> {
    let faces = groups
        .iter()
        .filter(|group| group.role() == DesignOperandRole::ROLE_0X10)
        .count();
    let shared = match bevels {
        [bevel] if groups.len() <= 1 || (faces != 0 && groups.len() - faces == 1) => Some(*bevel),
        _ => None,
    };
    if groups.is_empty() {
        let bevel = shared.unwrap_or(Bevel::Unread);
        return vec![BevelSet::new(None, bevel)];
    }
    let matched = bevels.len() == groups.len();
    let mut sets = Vec::new();
    for (index, group) in groups.iter().enumerate() {
        let bevel = match shared {
            Some(bevel) => bevel,
            None if matched => bevels[index],
            None => Bevel::Unread,
        };
        sets.push(BevelSet {
            shared: shared.is_some() && groups.len() > 1,
            ..BevelSet::new(Some(group), bevel)
        });
    }
    sets
}

fn by_order<'a>(records: &impl Records<'a>) -> Vec<Bevel<'a>> {
    let ordered = |roles: &[&str], quantity| records.ordered(roles, quantity);
    let [first, second] = [
        ["Distance 1", "Distance 2"],
        ["leftDistance", "rightDistance"],
    ]
    .map(|roles| roles.map(|role| ordered(&[role], Quantity::LENGTH)))
    .into_iter()
    .find(|[_, second]| !second.is_empty())
    .unwrap_or_default();
    let angles = ordered(ANGLE_KINDS, Quantity::ANGLE);
    let distances = ordered(DISTANCE_KINDS, Quantity::LENGTH);
    let pairs = |left: Vec<Scalar<'a>>, right: Vec<Scalar<'a>>, form: fn([Scalar<'a>; 2]) -> _| {
        if left.len() == right.len() {
            left.into_iter()
                .zip(right)
                .map(|(left, right)| form([left, right]))
                .collect()
        } else {
            Vec::new()
        }
    };
    if !second.is_empty() {
        pairs(first, second, Bevel::Distances)
    } else if !angles.is_empty() {
        pairs(distances, angles, Bevel::DistanceAngle)
    } else {
        distances.into_iter().map(Bevel::Distance).collect()
    }
}
