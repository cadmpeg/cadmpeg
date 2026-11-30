// SPDX-License-Identifier: Apache-2.0
//! Fillets and chamfers in the v11 design layer (§6.4).

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::names::{CodecName, NameKind};
use cadmpeg_ir::design::ops::dressup::{
    Along, BlendControls, Chamfer, ChamferSet, ChamferSize, CornerStyle, Fillet, FilletProfile,
    FilletSection, FilletSet, FilletSize, RoundSide, StationAt, Stations, ValueStation,
};
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterValue};
use cadmpeg_ir::design::selection::{MemberOrder, Selection, SelectionRule};
use cadmpeg_ir::design::units::Quantity;
use cadmpeg_ir::scalar::{
    Fraction, InteriorAngle, Length, NonNegativeLength, PositiveLength, PositiveReal,
};

use super::body::{chained, ruled, Source, MM_PER_CM};
use crate::design::decode::operands::fillets::fillet_edge_and_face_groups;
use crate::design::decode::scopes::chamfer_set::{ANGLE_KINDS, DISTANCE_KINDS};
use crate::records::feature::chamfer_set::{
    DesignChamferCornerType, DesignChamferScope, DesignChamferSet, DesignChamferSetSpec,
};
use crate::records::feature::fillet_set::{
    DesignFilletScope, DesignFilletSet, DesignFilletSetLaw, DesignFilletSetListForm,
};
use crate::records::feature::fixed_parameters::{
    DesignFixedChamferDistance, DesignFixedChamferParameters, DesignFixedFilletGroup,
    DesignFixedFilletLaw, DesignFixedFilletScalar,
};
use crate::records::recipes::ConstructionRecipeKind;
use crate::records::topology::construction::DesignConstructionOperandGroup;
use crate::records::topology::extrude_selection::DesignOperandRole;
use crate::records::topology::fillet::{DesignFilletRadiusGroup, DesignFilletRadiusLaw};

type Group = DesignConstructionOperandGroup;

/// One stored scalar of a set.
#[derive(Clone, Copy)]
enum Scalar<'a> {
    /// The value of the owner record.
    Owner(u32),
    /// The value of the lane record, in its own unit.
    Lane { record: u32, value: f64 },
    /// The parameter.
    Parameter(&'a DesignParameter),
}

impl Scalar<'_> {
    fn dimension<T>(
        self,
        quantity: Quantity,
        source: &Source<'_>,
        literal: impl Fn(f64) -> Option<T>,
    ) -> Option<Dimension<T>> {
        match self {
            Self::Owner(record) => source.scalar(record, quantity, literal),
            Self::Lane { record, value } => {
                Some(source.owned(literal(value)?, value, quantity, record))
            }
            Self::Parameter(parameter) => Some(Dimension::Parameter(parameter.id.clone())),
        }
    }

    fn length(self, source: &Source<'_>) -> Option<Dimension<PositiveLength>> {
        self.dimension(Quantity::LENGTH, source, |value| {
            PositiveLength::new(value * MM_PER_CM)
        })
    }

    /// The stored value, in its own unit where a record stores it.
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

enum Law<'a> {
    Radius(Scalar<'a>),
    Chord(Scalar<'a>),
    Offsets([Scalar<'a>; 2]),
    /// The radii at the two ends, and the radius and the position of each
    /// station between them.
    Variable {
        ends: [Scalar<'a>; 2],
        middle: Vec<[Scalar<'a>; 2]>,
    },
    Unread,
}

/// One set of a fillet, as its records store it.
struct Round<'a> {
    group: Option<&'a Group>,
    law: Law<'a>,
    weight: Option<Scalar<'a>>,
    /// The set record, where the scope names one.
    stored: Option<&'a DesignFilletSet>,
}

fn blend_controls(corner_style: Option<CornerStyle>) -> BlendControls {
    BlendControls {
        corner_style,
        corners: Vec::new(),
        limits: Vec::new(),
        keep: None,
        transitions: Vec::new(),
        overflow: None,
        keep_features: None,
        round_corners: None,
    }
}

/// The operand groups of the scope that have members.
fn groups<'a>(source: &Source<'a>) -> Vec<&'a Group> {
    source
        .read
        .groups(source.scope)
        .iter()
        .copied()
        .filter(|group| !group.members().is_empty())
        .collect()
}

/// The edges that `group` selects: the edges of its faces, where its role is
/// the face role.
fn edges<O: MemberOrder>(
    group: Option<&Group>,
    chain: Option<bool>,
    source: &mut Source<'_>,
) -> Selection<O> {
    let picks = source.members(group, "the edges of a set");
    let picks = if group.is_some_and(|group| group.role() == DesignOperandRole::ROLE_0X10) {
        ruled(
            picks,
            &SelectionRule::Of {
                kind: NameKind::Edge,
            },
        )
    } else {
        picks
    };
    match chain {
        Some(chain) => chained(picks, chain),
        None => picks,
    }
}

pub(super) fn fillet(stored: &DesignFilletScope, source: &mut Source<'_>) -> FeatureOperation {
    let mut native_options = NativeOptions::new();
    let sets = match full_round(source) {
        Some(set) => vec![set],
        None => {
            let rounds = rounds(stored, source);
            let count = rounds.len();
            let mut sets = Vec::new();
            for (index, round) in rounds.into_iter().enumerate() {
                let prefix = if count == 1 {
                    String::new()
                } else {
                    format!("set{}:", index + 1)
                };
                sets.push(edge_set(&round, &prefix, &mut native_options, source));
            }
            sets
        }
    };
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
        controls: blend_controls(corner_style),
        native_options,
        source_settings: NativeOptions::new(),
    }))
}

/// The set of a scope with no scalar whose one group selects a bounded face
/// and stores its automatic sides.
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

/// The sets of a fillet: the sets that its scope names, then the groups whose
/// law the order of the owners gives, else the groups of its scalar lanes.
fn rounds<'a>(stored: &'a DesignFilletScope, source: &Source<'a>) -> Vec<Round<'a>> {
    let groups = groups(source);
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
            stored: Some(set),
        })
        .collect::<Vec<_>>();
    // A short set names no weight: the weights of the scope follow the groups.
    if rounds
        .iter()
        .all(|round| round.stored.is_some_and(DesignFilletSet::is_short_constant))
    {
        let weights = source.ordered(&["TangencyWeight"], Quantity::REAL);
        if weights.len() == rounds.len() {
            let mut order = (0..rounds.len()).collect::<Vec<_>>();
            order.sort_by_key(|index| {
                rounds[*index]
                    .group
                    .map(|group| group.scope_reference_ordinal)
            });
            for (index, weight) in order.into_iter().zip(weights) {
                rounds[index].weight = Some(Scalar::Parameter(weight));
            }
        }
    }
    for assignment in source.read.fillet_radius_groups(source.scope) {
        let group = groups
            .iter()
            .copied()
            .find(|group| group.record_index == assignment.group_record_index);
        if !held(&rounds, group) {
            rounds.extend(assigned(assignment, group, source));
        }
    }
    if rounds.is_empty() {
        let lanes = stored.fixed.as_ref().map(|fixed| fixed.groups.as_slice());
        rounds = match (lanes, groups.as_slice()) {
            (Some(lanes), _) => lane_rounds(lanes, &groups, source),
            (None, []) => vec![by_role(None, source)],
            (None, [group]) => vec![by_role(Some(group), source)],
            (None, _) => Vec::new(),
        };
    }
    for group in groups {
        if !held(&rounds, Some(group)) {
            rounds.push(Round {
                group: Some(group),
                law: Law::Unread,
                weight: None,
                stored: None,
            });
        }
    }
    rounds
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

fn set_law<'a>(set: &DesignFilletSet) -> Law<'a> {
    match set.law {
        DesignFilletSetLaw::Constant {
            radius_owner_record_index,
        } => Law::Radius(Scalar::Owner(radius_owner_record_index)),
        DesignFilletSetLaw::Chordal {
            chord_length_owner_record_index,
        } => Law::Chord(Scalar::Owner(chord_length_owner_record_index)),
        DesignFilletSetLaw::Asymmetric {
            offset_one_owner_record_index,
            offset_two_owner_record_index,
        } => Law::Offsets(
            [offset_one_owner_record_index, offset_two_owner_record_index].map(Scalar::Owner),
        ),
        DesignFilletSetLaw::Variable {
            start_radius_owner_record_index,
            end_radius_owner_record_index,
            middle,
        } => Law::Variable {
            ends: [
                start_radius_owner_record_index,
                end_radius_owner_record_index,
            ]
            .map(Scalar::Owner),
            middle: middle
                .map(|station| {
                    [
                        station.radius_owner_record_index,
                        station.position_owner_record_index,
                    ]
                    .map(Scalar::Owner)
                })
                .to_vec(),
        },
    }
}

fn assigned<'a>(
    assignment: &DesignFilletRadiusGroup,
    group: Option<&'a Group>,
    source: &Source<'a>,
) -> Option<Round<'a>> {
    let owner = |parameter: u32| {
        source
            .read
            .parameter_owner(source.scope, parameter)
            .map(Scalar::Owner)
    };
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
        } => Law::Offsets([
            owner(*offset_one_parameter_record_index)?,
            owner(*offset_two_parameter_record_index)?,
        ]),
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
        stored: None,
    })
}

/// The sets of the scalar lanes: one law for an edge group and its face group,
/// else one law per edge group in reference order. Lanes that no group is known
/// to take keep their laws.
fn lane_rounds<'a>(
    lanes: &'a [DesignFixedFilletGroup],
    groups: &[&'a Group],
    source: &Source<'a>,
) -> Vec<Round<'a>> {
    let edges = groups
        .iter()
        .copied()
        .filter(|group| {
            group
                .members()
                .iter()
                .all(|member| source.read.is_edge(source.scope, member.value))
        })
        .collect::<Vec<_>>();
    let pairs: Vec<(&DesignFixedFilletGroup, Option<&Group>)> =
        match (lanes, fillet_edge_and_face_groups(groups)) {
            ([lane], Some(pair)) => pair.map(|group| (lane, Some(group))).to_vec(),
            _ if edges.len() == lanes.len() => {
                lanes.iter().zip(edges.into_iter().map(Some)).collect()
            }
            _ => lanes.iter().map(|lane| (lane, None)).collect(),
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
            stored: None,
        })
        .collect()
}

/// The one set of a fillet, from the roles of the parameters it owns.
fn by_role<'a>(group: Option<&'a Group>, source: &Source<'a>) -> Round<'a> {
    let ordered = |roles: &[&str], quantity| {
        source
            .ordered(roles, quantity)
            .into_iter()
            .map(Scalar::Parameter)
            .collect::<Vec<_>>()
    };
    let radius = ordered(&["Radius", "radius"], Quantity::LENGTH);
    let chord = ordered(&["ChordLen"], Quantity::LENGTH);
    let offsets = ["EdgeOffset1", "EdgeOffset2"].map(|role| ordered(&[role], Quantity::LENGTH));
    let ends = ["StartRadius", "EndRadius"].map(|role| ordered(&[role], Quantity::LENGTH));
    let radii = ordered(&["MidRadius"], Quantity::LENGTH);
    let positions = ordered(&["MidParams"], Quantity::REAL);
    let law = match (
        radius.as_slice(),
        chord.as_slice(),
        [offsets[0].as_slice(), offsets[1].as_slice()],
        [ends[0].as_slice(), ends[1].as_slice()],
    ) {
        (&[radius], [], [[], []], [[], []]) => Law::Radius(radius),
        ([], &[chord], [[], []], [[], []]) => Law::Chord(chord),
        ([], [], [&[first], &[second]], [[], []]) => Law::Offsets([first, second]),
        ([], [], [[], []], [&[start], &[end]]) if radii.len() == positions.len() => Law::Variable {
            ends: [start, end],
            middle: radii
                .into_iter()
                .zip(positions)
                .map(|(radius, position)| [radius, position])
                .collect(),
        },
        _ => Law::Unread,
    };
    let weight = ordered(&["TangencyWeight"], Quantity::REAL);
    Round {
        group,
        law,
        weight: match weight.as_slice() {
            [weight] => Some(*weight),
            _ => None,
        },
        stored: None,
    }
}

fn edge_set(
    round: &Round<'_>,
    prefix: &str,
    native_options: &mut NativeOptions,
    source: &mut Source<'_>,
) -> FilletSet {
    // The form with the continuity byte is the form whose chain byte is read.
    let curvature = round.stored.and_then(|set| set.curvature_continuity);
    let chain = curvature.and(round.stored.and_then(|set| set.tangent_chain));
    let edges = edges(round.group, chain, source);
    let size = match &round.law {
        Law::Radius(radius) => radius.length(source).map(FilletSize::Radius),
        Law::Chord(chord) => chord.length(source).map(FilletSize::Chord),
        Law::Offsets(offsets) => {
            for (role, offset) in ["EdgeOffset1", "EdgeOffset2"].into_iter().zip(offsets) {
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
            Some(FilletSize::Native(cadmpeg_core::nonblank_literal!(
                "f3d:asymmetric"
            )))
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
            profile: curvature.map(|curvature| {
                if curvature {
                    FilletProfile::CurvatureContinuous { shape: None }
                } else {
                    FilletProfile::Circular
                }
            }),
            weight,
        },
        spine: None,
        hold: [None, None],
    }
}

/// The radii of a set by their positions on its chain.
fn stations(
    [start, end]: [Scalar<'_>; 2],
    middle: &[[Scalar<'_>; 2]],
    source: &Source<'_>,
) -> Option<FilletSize> {
    let mut middle = middle
        .iter()
        .map(|[radius, position]| Some((position.value(source)?, *radius, *position)))
        .collect::<Option<Vec<_>>>()?;
    middle.sort_by(|left, right| left.0.total_cmp(&right.0));
    let station = |fraction, radius: Scalar<'_>| {
        Some(ValueStation {
            at: StationAt::Parameter {
                along: Along::Chain {},
                fraction: Some(fraction),
            },
            value: Some(radius.dimension(Quantity::LENGTH, source, |value| {
                NonNegativeLength::new(value * MM_PER_CM)
            })?),
        })
    };
    let end_at = |value| Some(Dimension::Literal(Fraction::new(value)?));
    let mut points = vec![station(end_at(0.0)?, start)?];
    for (_, radius, position) in middle {
        let fraction = position.dimension(Quantity::REAL, source, Fraction::new)?;
        points.push(station(fraction, radius)?);
    }
    points.push(station(end_at(1.0)?, end)?);
    Some(FilletSize::Variable(Stations {
        points,
        law: None,
        chain_start: None,
    }))
}

/// The scalars of a chamfer set by the form that the set stores.
#[derive(Clone, Copy)]
enum Bevel<'a> {
    Distance(Scalar<'a>),
    Distances([Scalar<'a>; 2]),
    DistanceAngle([Scalar<'a>; 2]),
    Unread,
}

pub(super) fn chamfer(stored: &DesignChamferScope, source: &mut Source<'_>) -> FeatureOperation {
    let groups = groups(source)
        .into_iter()
        .filter(|group| group.extrude_role().is_none())
        .collect::<Vec<_>>();
    let sets = match (&stored.sets, &stored.fixed) {
        (Some(list), _) => listed(&list.sets, &groups, source),
        (None, Some(fixed)) => {
            let lane = |distance: &DesignFixedChamferDistance| Scalar::Lane {
                record: distance.record_index,
                value: distance.value.get(),
            };
            let bevel = match fixed {
                DesignFixedChamferParameters::EqualDistance { distance } => {
                    Bevel::Distance(lane(distance))
                }
                DesignFixedChamferParameters::TwoDistances { first, second } => {
                    Bevel::Distances([lane(first), lane(second)])
                }
            };
            paired(&[bevel], &groups, source)
        }
        (None, None) => paired(&by_order(source), &groups, source),
    };
    let corner_style = stored.sets.as_ref().map(|list| {
        CornerStyle::Native(match list.corner_type {
            DesignChamferCornerType::Chamfer => cadmpeg_core::nonblank_literal!("f3d:chamfer"),
            DesignChamferCornerType::Miter => cadmpeg_core::nonblank_literal!("f3d:miter"),
            DesignChamferCornerType::Blend => cadmpeg_core::nonblank_literal!("f3d:blend"),
        })
    });
    FeatureOperation::Chamfer(Box::new(Chamfer {
        sets,
        controls: blend_controls(corner_style),
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }))
}

/// The sets that the scope names. The face groups beside the edge group of one
/// set take its size.
fn listed(
    stored: &[DesignChamferSet],
    groups: &[&Group],
    source: &mut Source<'_>,
) -> Vec<ChamferSet> {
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
        // The chain byte of the other forms is a flag of unread meaning.
        let equal = matches!(bevel, Bevel::Distance(_))
            && usize::try_from(set.frame_length) == Ok(crate::layout::chamfer_set_equal::LEN);
        let named = groups
            .iter()
            .copied()
            .find(|group| group.record_index == set.group_record_index);
        let chain = equal.then_some(set.tangent_chain);
        let reversed = Some(set.distance_reversed);
        sets.push(bevel_set(named, bevel, chain, reversed, source));
        if let [_] = stored {
            for group in groups.iter().filter(|group| {
                group.role() == DesignOperandRole::ROLE_0X10
                    && group.record_index != set.group_record_index
            }) {
                sets.push(bevel_set(Some(group), bevel, chain, reversed, source));
            }
        }
    }
    for group in groups.iter().filter(|group| {
        !stored
            .iter()
            .any(|set| set.group_record_index == group.record_index)
            && (stored.len() != 1 || group.role() != DesignOperandRole::ROLE_0X10)
    }) {
        sets.push(bevel_set(Some(group), Bevel::Unread, None, None, source));
    }
    sets
}

/// The sets of a scope that names none: one size for the one edge group and
/// its face groups, else one size per group in reference order.
fn paired(bevels: &[Bevel<'_>], groups: &[&Group], source: &mut Source<'_>) -> Vec<ChamferSet> {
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
        return vec![bevel_set(None, bevel, None, None, source)];
    }
    let matched = bevels.len() == groups.len();
    let mut sets = Vec::new();
    for (index, group) in groups.iter().enumerate() {
        let bevel = match shared {
            Some(bevel) => bevel,
            None if matched => bevels[index],
            None => Bevel::Unread,
        };
        sets.push(bevel_set(Some(group), bevel, None, None, source));
    }
    sets
}

/// The sizes that the parameters of the scope give in the order of their
/// owners.
fn by_order<'a>(source: &Source<'a>) -> Vec<Bevel<'a>> {
    let ordered = |roles: &[&str], quantity| {
        source
            .ordered(roles, quantity)
            .into_iter()
            .map(Scalar::Parameter)
            .collect::<Vec<_>>()
    };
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

fn bevel_set(
    group: Option<&Group>,
    bevel: Bevel<'_>,
    chain: Option<bool>,
    reversed: Option<bool>,
    source: &mut Source<'_>,
) -> ChamferSet {
    let edges = edges(group, chain, source);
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
    if sided && reversed.is_none() {
        source.unstated("the side of a set");
    }
    ChamferSet {
        edges,
        size,
        reference: None,
        flip: reversed.filter(|_| sided).map(Dimension::Literal),
        measure: None,
    }
}

#[cfg(test)]
mod tests;
