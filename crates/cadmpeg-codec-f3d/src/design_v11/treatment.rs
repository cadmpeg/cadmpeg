// SPDX-License-Identifier: Apache-2.0
//! Fillets and chamfers in the v11 design layer (§6.4).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::names::{CodecName, NameKind};
use cadmpeg_ir::design::ops::dressup::{
    Along, BlendControls, Chamfer, ChamferSet, ChamferSize, CornerStyle, Fillet, FilletProfile,
    FilletSection, FilletSet, FilletSize, RoundSide, Stations, ValueStation,
};
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::parameter::ParameterValue;
use cadmpeg_ir::design::selection::{MemberOrder, Picks, RuleTerm, Selection, SelectionRule};
use cadmpeg_ir::design::units::Quantity;
use cadmpeg_ir::scalar::{
    Fraction, InteriorAngle, Length, NonNegativeLength, PositiveLength, PositiveReal,
};

use super::body::{chained, ruled, Source, MM_PER_CM};
use super::read::Read;
use crate::design::treatment_sets::{self, Bevel, BevelSet, Law, Round, Scalar};
use crate::loss::F3dLossCode;
use cadmpeg_f3d_native::records::feature::chamfer_set::{
    DesignChamferCornerType, DesignChamferScope, DesignChamferSet,
};
use cadmpeg_f3d_native::records::feature::fillet_set::{
    DesignFilletScope, DesignFilletSetListForm,
};
use cadmpeg_f3d_native::records::recipes::ConstructionRecipeKind;
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup;
use cadmpeg_f3d_native::records::topology::extrude_selection::DesignOperandRole;
use cadmpeg_f3d_native::records::topology::fillet::DesignFilletRadiusGroup;

type Group = DesignConstructionOperandGroup;

impl Scalar<'_> {
    fn dimension<T>(
        self,
        quantity: Quantity,
        source: &mut Source<'_>,
        literal: impl Fn(f64) -> Option<T>,
    ) -> Option<Dimension<T>> {
        match self {
            Self::Owner(record) => source.scalar(record, quantity, literal),
            Self::Lane { record, value } => {
                let literal = literal(value)?;
                let value = if quantity == Quantity::LENGTH {
                    value * MM_PER_CM
                } else {
                    value
                };
                if source.scope.kind()
                    == cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::Fillet
                {
                    return Some(source.owned(literal, value, quantity, record));
                }
                let value = source.linked(literal, value, quantity, record);
                if matches!(value, Dimension::Literal(_)) {
                    source.cached(record);
                }
                Some(value)
            }
            Self::Parameter(parameter) => Some(Dimension::Parameter(parameter.id.clone())),
        }
    }

    fn length(self, source: &mut Source<'_>) -> Option<Dimension<PositiveLength>> {
        self.dimension(Quantity::LENGTH, source, |value| {
            PositiveLength::new(value * MM_PER_CM)
        })
    }

    fn value(self, source: &Source<'_>) -> Option<f64> {
        match self {
            Self::Owner(record) => Some(
                source
                    .read
                    .scalar_owner(source.scope, record)?
                    .evaluated_value()
                    .get(),
            ),
            Self::Lane { value, .. } => Some(value),
            Self::Parameter(parameter) => match &parameter.value {
                Some(ParameterValue::Number(value)) => Some(value.get()),
                _ => None,
            },
        }
    }
}

fn blend_controls(corner_style: Option<CornerStyle>) -> BlendControls {
    BlendControls {
        corner_style,
        ..BlendControls::default()
    }
}

impl<'a> treatment_sets::Records<'a> for Source<'a> {
    fn groups(&self) -> Vec<&'a Group> {
        self.read
            .groups(self.scope)
            .iter()
            .copied()
            .filter(|group| !group.members().is_empty())
            .collect()
    }

    fn radius_groups(&self) -> Vec<&'a DesignFilletRadiusGroup> {
        self.read.fillet_radius_groups(self.scope).to_vec()
    }

    fn owner(&self, parameter: u32) -> Option<u32> {
        self.read.parameter_owner(self.scope, parameter)
    }

    fn scalar_record(&self, scalar: Scalar<'a>) -> Option<u32> {
        match scalar {
            Scalar::Owner(record) => self.read.scalar_owner(self.scope, record).map(|_| record),
            Scalar::Lane { record, .. } => Some(record),
            Scalar::Parameter(parameter) => self.owner_record(parameter),
        }
    }

    fn is_edge(&self, record: u32) -> bool {
        self.read.is_edge(self.scope, record)
    }

    fn ordered(&self, roles: &[&str], quantity: Quantity) -> Vec<Scalar<'a>> {
        Source::ordered(self, roles, quantity)
            .into_iter()
            .map(Scalar::Parameter)
            .collect()
    }
}

fn edges<O: MemberOrder>(
    group: Option<&Group>,
    chain: Option<bool>,
    source: &mut Source<'_>,
) -> Selection<O> {
    let picks = source.members(group, "the edges of a set");
    let face_role = group.is_some_and(|group| group.role() == DesignOperandRole::ROLE_0X10);
    let picks = if face_role {
        ruled(
            picks,
            &SelectionRule::Of {
                kind: NameKind::Edge,
            },
        )
    } else {
        picks
    };
    let selection = match chain {
        Some(chain) => chained(picks, chain),
        None => picks,
    };
    if chain == Some(true) && !face_role {
        explicit_chained_group(selection)
    } else {
        selection
    }
}

fn explicit_chained_group<O: MemberOrder>(selection: Selection<O>) -> Selection<O> {
    let group_rule = cadmpeg_ir::codec_name!("f3d:operand_group");
    let picks = match selection.picks {
        Picks::Rule {
            terms,
            excluded,
            resolved,
            // A set that is not held keeps its rule: the seeds are not all of it.
        } if resolved.is_some() => Picks::Rule {
            terms: terms
                .into_iter()
                .map(|term| {
                    let rule = match term.rule {
                        SelectionRule::Native(name) if name == group_rule => {
                            SelectionRule::Explicit
                        }
                        other => other,
                    };
                    RuleTerm { rule, ..term }
                })
                .collect(),
            excluded,
            resolved,
        },
        other => other,
    };
    Selection { picks, ..selection }
}

pub(super) fn fillet(stored: &DesignFilletScope, source: &mut Source<'_>) -> FeatureOperation {
    let mut native_options = NativeOptions::new();
    let sets = match listed_full_rounds(stored, source)
        .or_else(|| full_round(source).map(|set| vec![set]))
    {
        Some(sets) => sets,
        None => {
            let rounds = treatment_sets::rounds(stored, source);
            assume_weights(&rounds, source);
            assume_superseded_groups(&rounds, source);
            let count = rounds.len();
            let mut sets = Vec::new();
            let chains = tangent_chains(stored, &rounds, source);
            for (index, (round, chain)) in rounds.into_iter().zip(chains).enumerate() {
                let prefix = if count == 1 {
                    String::new()
                } else {
                    match index.checked_add(1_usize) {
                        Some(one_based) => format!("set{one_based}:"),
                        None => format!("set{index}:"),
                    }
                };
                sets.push(edge_set(
                    &round,
                    chain,
                    &prefix,
                    &mut native_options,
                    source,
                ));
            }
            sets
        }
    };
    lost_groups(source);
    let corner_style = stored
        .sets
        .as_ref()
        .filter(|list| list.form == DesignFilletSetListForm::Current)
        .map(|list| {
            if list.rolling_ball_corner {
                CornerStyle::RollingBall
            } else {
                CornerStyle::Setback
            }
        });
    FeatureOperation::Fillet(Box::new(Fillet {
        sets,
        native_options,
        ..Fillet::new(blend_controls(corner_style))
    }))
}

fn lost_groups(source: &mut Source<'_>) {
    let lost = source
        .read
        .groups(source.scope)
        .iter()
        .enumerate()
        .filter(|(_, group)| {
            !group.members().is_empty()
                && group.lost_edge_references.len() == group.members().len()
                && group.selected.as_ref().is_none_or(|selected| {
                    selected.slots.is_empty() && selected.member_slots.iter().all(Option::is_none)
                })
        })
        .map(|(ordinal, _)| ordinal)
        .collect::<Vec<_>>();
    for ordinal in lost {
        source.assume(
            F3dLossCode::FeatureEdgeGroupMembersLost,
            format!(
                "Fillet group {ordinal} selects no edge: every member is a lost edge reference"
            ),
        );
    }
}

/// Charges the groups with members that no set of `rounds` treats.
fn assume_superseded_groups(rounds: &[Round<'_>], source: &mut Source<'_>) {
    let treated = |group: &DesignConstructionOperandGroup| {
        rounds
            .iter()
            .filter_map(|round| round.group)
            .any(|held| held.record_index == group.record_index)
    };
    let superseded = source
        .read
        .groups(source.scope)
        .iter()
        .filter(|group| !group.members().is_empty() && !treated(group))
        .count();
    if superseded > 0 {
        source.assume(
            F3dLossCode::FeatureFilletGroupUnlistedAssumed,
            format_args!(
                "{superseded} groups of the reference table are superseded picks: the set list does not name them"
            ),
        );
    }
}

fn assume_weights(rounds: &[Round<'_>], source: &mut Source<'_>) {
    let by_order = rounds
        .iter()
        .any(|round| round.stored.is_some() && matches!(round.weight, Some(Scalar::Parameter(_))));
    if by_order {
        source.assume(
            F3dLossCode::FeatureFilletSetInputUnresolved,
            "the tangency weights go to the short sets in the order of their owners and groups",
        );
    }
    let stated = rounds.iter().filter(|round| round.weight.is_some()).count();
    if source.ordered(&["TangencyWeight"], Quantity::REAL).len() > stated {
        source.unstated("a tangency weight");
    }
}

/// The full rounds that the prefix of the scope lists, in list order.
fn listed_full_rounds(
    stored: &DesignFilletScope,
    source: &mut Source<'_>,
) -> Option<Vec<FilletSet>> {
    let list = stored.full_rounds.as_ref()?;
    let scope = source.scope;
    if scope
        .reference_members()
        .values()
        .any(|record| source.read.scalar_owner(scope, *record).is_some())
    {
        source.unstated("a parameter of a full round");
    }
    let unlisted = source
        .read
        .groups(source.scope)
        .iter()
        .filter(|group| list.round(group.record_index).is_none())
        .count();
    if unlisted > 0 {
        source.assume(
            F3dLossCode::FeatureFilletFullRoundGroupUnlistedAssumed,
            format_args!(
                "{unlisted} groups of the reference table are superseded picks: the full-round list does not name them"
            ),
        );
    }
    Some(
        list.rounds
            .iter()
            .map(|round| {
                let group = source.read.group_at(source.scope, round.group_record_index);
                FilletSet::FullRound {
                    first: RoundSide::Automatic {},
                    center: source.members(group, "the center face"),
                    second: RoundSide::Automatic {},
                }
            })
            .collect(),
    )
}

fn full_round(source: &mut Source<'_>) -> Option<FilletSet> {
    let scope = source.scope;
    let owned = scope
        .reference_members()
        .values()
        .any(|record| source.read.scalar_owner(scope, *record).is_some());
    let [group] = source.read.groups(scope) else {
        return None;
    };
    let ([member], [record], [flag]) = (
        group.members(),
        group.frame.trailing_records(),
        group.frame.trailing_flags(),
    ) else {
        return None;
    };
    let face = source.read.face(scope, member.value)?;
    let automatic = !owned
        && group.role() == DesignOperandRole::BODIES_A
        && record.value == flag.record_index
        && flag.value
        && !group.frame.variant
        && face.recipe_kind == ConstructionRecipeKind::BoundedFace;
    automatic.then(|| FilletSet::FullRound {
        first: RoundSide::Automatic {},
        center: source.members(Some(group), "the center face"),
        second: RoundSide::Automatic {},
    })
}

/// The tangent chain of each round that has an edge group.
fn tangent_chains(
    stored: &DesignFilletScope,
    rounds: &[Round<'_>],
    source: &mut Source<'_>,
) -> Vec<Option<bool>> {
    let listed = |group: &Group| {
        let mut sets = stored.sets.iter().flat_map(|list| &list.sets);
        sets.find(|set| set.group_record_index == group.record_index)
    };
    let (mut earlier, mut absent) = (false, false);
    let chains = rounds
        .iter()
        .map(|round| {
            let group = round.group?;
            let set = round.stored.or_else(|| listed(group));
            let flag = set.and_then(|set| set.tangent_chain);
            if set.is_none_or(|set| set.curvature_continuity.is_none()) {
                earlier |= flag.is_some();
                absent |= flag.is_none();
            }
            Some(flag.unwrap_or(false))
        })
        .collect();
    if earlier {
        source.assume(
            F3dLossCode::FeatureFilletTangentChainAssumed,
            "the flag byte of a set below type version 10 is read as its tangent chain (DR-390)",
        );
    }
    if absent {
        source.assume(
            F3dLossCode::FeatureFilletTangentChainAssumed,
            "a set stores no tangent-chain flag: the edges of its group are read as every edge that it rounds, and its propagation as off (DR-390)",
        );
    }
    chains
}

fn edge_set(
    round: &Round<'_>,
    chain: Option<bool>,
    prefix: &str,
    native_options: &mut NativeOptions,
    source: &mut Source<'_>,
) -> FilletSet {
    let curvature = round.stored.and_then(|set| set.curvature_continuity);
    let two_offsets = matches!(round.law, Law::Offsets { .. });
    if let Some(stored) = curvature.filter(|_| two_offsets) {
        source.assume(
            F3dLossCode::FeatureFilletSetFlagAssumed,
            format_args!(
                "the section of a two-offset set is not stated: its curvature-continuity byte is {}, and both values give the same solid (DR-4212A)",
                u8::from(stored)
            ),
        );
    }
    let edges = edges(round.group, chain, source);
    let size = match &round.law {
        Law::Radius(radius) => radius.length(source).map(FilletSize::Radius),
        Law::Chord(chord) => chord.length(source).map(FilletSize::Chord),
        Law::Offsets { stored, reversed } => {
            if curvature.is_none() {
                source.assume(
                    F3dLossCode::FeatureFilletOffsetSideAssumed,
                    "a set without a reversal byte is read as unreversed: EdgeOffset1 is the offset on the face whose loop traverses the edge in its own direction (DR-1279)",
                );
            }
            Some(offset_size(
                *stored,
                *reversed,
                prefix,
                native_options,
                source,
            ))
        }
        Law::Variable { ends, middle } => stations(*ends, middle, source),
        Law::Unread => None,
    };
    if size.is_none() {
        source.unstated("the size of a set");
    }
    let weight = round.weight.and_then(|weight| {
        let read = weight.dimension(Quantity::REAL, source, PositiveReal::new);
        if read.is_none() {
            source.unstated("the tangency weight of a set");
        }
        read
    });
    FilletSet::Edges {
        edges,
        section: FilletSection {
            size,
            profile: curvature.filter(|_| !two_offsets).map(|curvature| {
                if curvature {
                    FilletProfile::CurvatureContinuous { shape: None }
                } else {
                    FilletProfile::Circular
                }
            }),
            weight,
            ..FilletSection::new()
        },
        spine: None,
        hold: [None, None],
    }
}

fn offset_size(
    stored: [Scalar<'_>; 2],
    reversed: bool,
    prefix: &str,
    native_options: &mut NativeOptions,
    source: &mut Source<'_>,
) -> FilletSize {
    let mut lengths =
        [("EdgeOffset1", stored[0]), ("EdgeOffset2", stored[1])].map(|(role, offset)| {
            let length = offset.length(source);
            if length.is_none() {
                let name =
                    CodecName::new(&cadmpeg_ir::codec_id!("f3d"), &format!("{prefix}{role}"));
                let value = offset.dimension(Quantity::LENGTH, source, |value| {
                    Length::new(value * MM_PER_CM)
                });
                match name.zip(value) {
                    Some((name, value)) => {
                        native_options.insert(name, NativeOption::Length(value));
                    }
                    None => source.unstated("an offset of a set"),
                }
            }
            length
        });
    if reversed {
        lengths.reverse();
    }
    let [first, second] = lengths;
    FilletSize::Offsets { first, second }
}

fn stations(
    [start, end]: [Scalar<'_>; 2],
    middle: &[[Scalar<'_>; 2]],
    source: &mut Source<'_>,
) -> Option<FilletSize> {
    let mut middle = middle
        .iter()
        .map(|[radius, position]| {
            let at = position.value(source).filter(|at| *at > 0.0 && *at < 1.0)?;
            Some((at, *radius, *position))
        })
        .collect::<Option<Vec<_>>>()?;
    let sorted = middle.is_sorted_by(|left, right| left.0.total_cmp(&right.0).is_le());
    middle.sort_by(|left, right| left.0.total_cmp(&right.0));
    let station = |fraction, radius: Scalar<'_>, source: &mut Source<'_>| {
        let value = radius.dimension(Quantity::LENGTH, source, |value| {
            NonNegativeLength::new(value * MM_PER_CM)
        })?;
        Some(ValueStation::at_fraction(
            Along::Chain {},
            fraction,
            Some(value),
        ))
    };
    let mut points = vec![station(Dimension::Literal(Fraction::ZERO), start, source)?];
    for (_, radius, position) in middle {
        let fraction = position.dimension(Quantity::REAL, source, Fraction::new)?;
        points.push(station(fraction, radius, source)?);
    }
    points.push(station(Dimension::Literal(Fraction::ONE), end, source)?);
    if !sorted {
        source.assume(
            F3dLossCode::FeatureFilletMidpointOrderAssumed,
            "the pairs of a middle radius and its position are stated by increasing position",
        );
    }
    Some(FilletSize::Variable(Stations {
        points,
        ..Stations::new()
    }))
}

pub(super) fn chamfer(stored: &DesignChamferScope, source: &mut Source<'_>) -> FeatureOperation {
    let sets = treatment_sets::bevels(stored, source);
    assume_bevels(stored, &sets, source);
    let sets = sets.into_iter().map(|set| bevel_set(set, source)).collect();
    let corner_style = stored.sets.as_ref().map(|list| {
        CornerStyle::Native(match list.corner_type {
            DesignChamferCornerType::Chamfer => cadmpeg_core::nonblank_literal!("f3d:chamfer"),
            DesignChamferCornerType::Miter => cadmpeg_core::nonblank_literal!("f3d:miter"),
            DesignChamferCornerType::Blend => cadmpeg_core::nonblank_literal!("f3d:blend"),
        })
    });
    FeatureOperation::Chamfer(Box::new(Chamfer {
        sets,
        ..Chamfer::new(blend_controls(corner_style))
    }))
}

fn assume_bevels<'a>(stored: &DesignChamferScope, sets: &[BevelSet<'a>], source: &mut Source<'a>) {
    let mut shared = sets
        .iter()
        .filter(|set| set.shared)
        .filter_map(|set| set.group);
    let names = |set: &DesignChamferSet, group: &DesignConstructionOperandGroup| {
        [set.group_record_index, set.face_group_record_index].contains(&Some(group.record_index))
    };
    let unlisted_face = |group: &DesignConstructionOperandGroup| {
        group.role() == DesignOperandRole::ROLE_0X10
            && !stored
                .sets
                .iter()
                .flat_map(|list| &list.sets)
                .any(|set| names(set, group))
    };
    if sets
        .iter()
        .filter(|set| set.shared && set.bevel.is_fixed())
        .filter_map(|set| set.group)
        .any(unlisted_face)
    {
        source.assume(
            F3dLossCode::ChamferFixedFaceGroupAssumed,
            "the fixed size applies to each face group beside the edge group (DR-891)",
        );
    }
    if sets.iter().any(|set| set.unlisted) {
        source.assume(
            F3dLossCode::FeatureChamferSetLayoutAssumed,
            "a set whose references do not name its scalars, or a group that no set names, takes the size that it has without the set list (DR-460)",
        );
    }
    if let Some([only]) = stored.sets.as_ref().map(|list| list.sets.as_slice()) {
        let unnamed_face = |set: &BevelSet<'a>| {
            set.shared
                && !set.unlisted
                && !set.bevel.is_fixed()
                && set.bevel.is_stated(&*source)
                && set.group.is_some_and(|group| {
                    group.role() == DesignOperandRole::ROLE_0X10 && !names(only, group)
                })
        };
        let edge_groups = sets
            .iter()
            .filter_map(|set| set.group)
            .filter(|group| group.role() != DesignOperandRole::ROLE_0X10)
            .count();
        if (only.face_group_record_index.is_some() || edge_groups != 1)
            && sets.iter().any(unnamed_face)
        {
            source.assume(
                F3dLossCode::FeatureChamferSetLayoutAssumed,
                "the size of the only set is also the size of a face group that it does not name, although the set names another face group or the scope does not have exactly one edge group that is read (DR-460)",
            );
        }
    }
    if shared.any(|group| {
        !matches!(
            group.role(),
            DesignOperandRole::ROLE_0X10 | DesignOperandRole::BODIES_B
        )
    }) {
        source.assume(
            F3dLossCode::ChamferEdgeRoleAssumed,
            "one size is the size of face groups and of a group whose role is not the edge role, which is read as the edge group",
        );
    }
    if sets
        .iter()
        .any(|set| set.group.is_some() && set.chain.is_none())
    {
        source.assume(
            F3dLossCode::ChamferTangentChainAssumed,
            "no tangent-chain flag is read for a group: its edges, or the edges of its faces, are read as every edge that its set bevels, and its propagation as off (DR-460)",
        );
    }
    for set in stored.sets.iter().flat_map(|list| &list.sets) {
        let not_faces = |group: &&DesignConstructionOperandGroup| {
            set.group_record_index.is_none()
                && names(set, group)
                && group.role() != DesignOperandRole::ROLE_0X10
        };
        if let Some(group) = sets.iter().filter_map(|set| set.group).find(not_faces) {
            source.assume(
                F3dLossCode::FeatureChamferSetLayoutAssumed,
                format_args!(
                    "group {} of set {} has no face role and is read as the face group (DR-460)",
                    group.record_index, set.record_index
                ),
            );
        }
        let members = sets
            .iter()
            .filter_map(|bevel| bevel.group)
            .find(|group| Some(group.record_index) == set.group_record_index)
            .map(|group| group.members().len());
        if set.distance_reversed.is_none() {
            source.assume(
                F3dLossCode::ChamferTangentChainAssumed,
                format_args!(
                    "the one flag byte of set {} is read as its tangent-chain flag (DR-460)",
                    set.record_index
                ),
            );
        }
        if members.is_some_and(|members| {
            u32::try_from(members).is_ok_and(|members| members < set.entry_count)
        }) {
            source.assume(
                F3dLossCode::ChamferTangentChainAssumed,
                format_args!(
                    "the group of set {} has fewer members than its entry count and is read as the edges that the set treats (DR-460)",
                    set.record_index
                ),
            );
        }
    }
}

fn holds_only(source: &Source<'_>, current: &[&str], older: &[&str]) -> bool {
    current.iter().all(|role| !source.held(role).is_empty())
        && older.iter().all(|role| source.held(role).is_empty())
}

fn bevel_set(set: BevelSet<'_>, source: &mut Source<'_>) -> ChamferSet {
    let BevelSet {
        group,
        bevel,
        chain,
        reversed,
        shared,
        entry_count,
        unlisted: _,
    } = set;
    let edges = edges(group, Some(chain.unwrap_or(false)), source);
    let size = match bevel {
        Bevel::Distance(distance) => distance.length(source).map(ChamferSize::Distance),
        Bevel::Distances(distances) => {
            let [first, second] = distances.map(|distance| distance.length(source));
            if first.is_none() || second.is_none() {
                source.unstated("a distance of a set");
            }
            Some(ChamferSize::Distances { first, second })
        }
        Bevel::DistanceAngle([distance, angle]) => {
            let distance = distance.length(source);
            let angle = angle.dimension(Quantity::ANGLE, source, InteriorAngle::new);
            if distance.is_none() || angle.is_none() {
                source.unstated("the distance or the angle of a set");
            }
            Some(ChamferSize::DistanceAngle { distance, angle })
        }
        Bevel::Unread => None,
    };
    if size.is_none() {
        source.unstated("the size of a set");
    }
    let sided = matches!(bevel, Bevel::Distances(_) | Bevel::DistanceAngle(_));
    // Only a set of the list has a chain flag.
    let without_reversal = reversed.is_none() && chain.is_some();
    let rotate_angle = holds_only(source, &["Rotate Angle"], &["rotateAngle", "Angle"]);
    let named = match bevel {
        Bevel::Distances(_) => holds_only(
            source,
            &["Distance 1", "Distance 2"],
            &["leftDistance", "rightDistance"],
        ),
        Bevel::DistanceAngle(_) => {
            rotate_angle && holds_only(source, &["Distance"], &["leftDistance"])
        }
        Bevel::Distance(_) | Bevel::Unread => false,
    };
    let settled = named
        && !shared
        && entry_count == Some(1)
        && reversed.is_some()
        && group.is_some_and(|group| Read::one_plain_edge(source.scope, group));
    if sided && !settled {
        source.assume(
            F3dLossCode::ChamferReferenceFaceAssumed,
            if source.scope.chamfer_specification().is_some() {
                "the prefix of the scope stores one specification with no known field for a reversal, which is read as not reversed, with the first size on the reference face (DR-341, DR-460)"
            } else if without_reversal {
                "the set stores no reversal byte, which is read as not reversed, with the first size on the reference face (DR-341, DR-460)"
            } else {
                "the first size of a set that is not known to treat one convex edge between two unsplit plane faces, or whose parameters do not have the current names, is read as the size on its reference face (DR-341)"
            },
        );
    }
    if matches!(size, Some(ChamferSize::DistanceAngle { .. })) && !settled {
        source.assume(
            F3dLossCode::ChamferAngleReferenceAssumed,
            "the stored angle is read as the angle from the face of the distance (DR-343)",
        );
    }
    let reversed = if without_reversal {
        Some(false)
    } else {
        reversed
    };
    if sided && reversed.is_none() {
        source.unstated("the side of a set");
    }
    ChamferSet {
        size,
        flip: reversed.filter(|_| sided).map(Dimension::Literal),
        ..ChamferSet::new(edges)
    }
}

#[cfg(test)]
mod tests;
