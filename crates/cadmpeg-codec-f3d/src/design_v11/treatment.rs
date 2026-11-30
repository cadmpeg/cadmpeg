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
use cadmpeg_ir::design::parameter::ParameterValue;
use cadmpeg_ir::design::selection::{MemberOrder, Selection, SelectionRule};
use cadmpeg_ir::design::units::Quantity;
use cadmpeg_ir::scalar::{
    Fraction, InteriorAngle, Length, NonNegativeLength, PositiveLength, PositiveReal,
};

use super::body::{chained, ruled, Source, MM_PER_CM};
use crate::design::treatment_sets::{self, Bevel, BevelSet, Law, Round, Scalar};
use crate::records::feature::chamfer_set::{DesignChamferCornerType, DesignChamferScope};
use crate::records::feature::fillet_set::{DesignFilletScope, DesignFilletSetListForm};
use crate::records::recipes::ConstructionRecipeKind;
use crate::records::topology::construction::DesignConstructionOperandGroup;
use crate::records::topology::extrude_selection::DesignOperandRole;
use crate::records::topology::fillet::DesignFilletRadiusGroup;

type Group = DesignConstructionOperandGroup;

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
            let rounds = treatment_sets::rounds(stored, source);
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

pub(super) fn chamfer(stored: &DesignChamferScope, source: &mut Source<'_>) -> FeatureOperation {
    let sets = treatment_sets::bevels(stored, source)
        .into_iter()
        .map(|set| bevel_set(set, source))
        .collect();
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

fn bevel_set(set: BevelSet<'_>, source: &mut Source<'_>) -> ChamferSet {
    let BevelSet {
        group,
        bevel,
        chain,
        reversed,
    } = set;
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
