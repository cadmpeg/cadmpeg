// SPDX-License-Identifier: Apache-2.0
//! The travel of an extrusion, by the records of its scope.
//!
//! [`Numbers`] and [`StoredSides`] read the stored form with the parameter of
//! each number. [`ExtrudeTravel`] is what the readers of history need of it.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::design::parameters::{design_angle, design_length};
use crate::design::sketches::SketchFrame;
use cadmpeg_f3d_native::records::feature::extrude::{
    DesignExtrudeExtent, DesignExtrudeMeasurement, DesignExtrudeOperation, DesignExtrudePrologue,
    DesignExtrudeStart,
};
use cadmpeg_f3d_native::records::feature::fixed_parameters::{
    DesignFixedExtrudeDistance, DesignFixedExtrudeParameters, DesignFixedExtrudeScalar,
};
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::parameters::DesignParameter;
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup;
use cadmpeg_f3d_native::records::topology::extrude_selection::{
    DesignExtrudeFaceRole, DesignOperandRole,
};
use cadmpeg_ir::design::options::SymmetricMeasure;
use cadmpeg_ir::design::units::Quantity;
use cadmpeg_ir::math::{Point3, Vector3};

use crate::design::parameters::DESIGN_LENGTH_TO_MILLIMETRE as MM_PER_CM;

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ExtrudeTravel {
    pub(crate) operation: DesignExtrudeOperation,
    pub(crate) reversed: Option<bool>,
    pub(crate) start: TravelStart,
    pub(crate) sides: TravelSides,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum TravelStart {
    ProfilePlane,
    Offset(f64),
    Faces { group: String, offset: f64 },
    Unread,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum TravelSides {
    One(TravelEnd),
    Two(TravelEnd, TravelEnd),
    Symmetric(TravelEnd),
    Unread,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum TravelEnd {
    Distance { length: f64, drafted: bool },
    Faces { group: String, offset: Option<f64> },
    Material,
    ThroughAll,
    Unread,
}

impl ExtrudeTravel {
    pub(crate) fn sign(&self) -> Option<f64> {
        self.reversed
            .map(|reversed| if reversed { -1.0 } else { 1.0 })
    }

    pub(crate) fn start_height(&self) -> Option<f64> {
        match self.start {
            TravelStart::ProfilePlane => Some(0.0),
            TravelStart::Offset(offset) => Some(offset),
            TravelStart::Faces { .. } | TravelStart::Unread => None,
        }
    }

    pub(crate) fn sweep(&self, frame: &SketchFrame) -> Option<(Vector3, Option<Point3>)> {
        let normal = frame.normal.get();
        let direction = normal.scale(self.sign()?).unit()?;
        let start = self
            .start_height()
            .map(|height| frame.origin.get().translated(normal, height));
        Some((direction, start))
    }

    pub(crate) fn heights(&self) -> Option<[f64; 2]> {
        let start = self.start_height()?;
        match &self.sides {
            TravelSides::One(end) => Some([start, start + self.sign()? * end.blind()?]),
            TravelSides::Two(first, second) => {
                let sign = self.sign()?;
                Some([
                    start + sign * first.blind()?,
                    start - sign * second.blind()?,
                ])
            }
            TravelSides::Symmetric(end) => {
                let half = end.blind()? / 2.0;
                Some([start - half, start + half])
            }
            TravelSides::Unread => None,
        }
    }

    /// How far the two ends are apart, where each side is a distance.
    pub(crate) fn distance(&self) -> Option<f64> {
        match &self.sides {
            TravelSides::One(end) | TravelSides::Symmetric(end) => end.length(),
            TravelSides::Two(first, second) => Some(first.length()? + second.length()?),
            TravelSides::Unread => None,
        }
    }

    pub(crate) fn reach(&self) -> Option<f64> {
        let start = self.start_height()?.abs();
        let length = match &self.sides {
            TravelSides::One(end) | TravelSides::Symmetric(end) => end.length()?,
            TravelSides::Two(first, second) => first.length()?.max(second.length()?),
            TravelSides::Unread => return None,
        };
        Some(start + length)
    }
}

impl TravelEnd {
    pub(crate) fn blind(&self) -> Option<f64> {
        match self {
            Self::Distance {
                length,
                drafted: false,
            } => Some(*length),
            _ => None,
        }
    }

    fn length(&self) -> Option<f64> {
        match self {
            Self::Distance { length, .. } => Some(length.abs()),
            _ => None,
        }
    }

    fn limited(&self) -> bool {
        matches!(self, Self::Faces { .. } | Self::Material)
    }
}

impl TravelSides {
    pub(crate) fn limited(&self) -> bool {
        match self {
            Self::One(end) | Self::Symmetric(end) => end.limited(),
            Self::Two(first, second) => first.limited() || second.limited(),
            Self::Unread => false,
        }
    }
}

pub(crate) struct LimitGroups<'a> {
    pub(crate) start: Vec<&'a DesignConstructionOperandGroup>,
    pub(crate) ends: Vec<&'a DesignConstructionOperandGroup>,
    /// Whether a selected-face start stores no start group: the one group that
    /// can select its faces belongs to the first side, or a scope with one
    /// distance holds only its profile and the bodies that it changes (DR-322),
    /// and no group that does not close can be the start group.
    pub(crate) start_absent: bool,
    /// The one termination group, where it belongs to the second side and the
    /// first side names no target (DR-360).
    pub(crate) second_alone: Option<&'a DesignConstructionOperandGroup>,
    /// The control prefix of the second side.
    pub(crate) second_prefix: u16,
}

pub(crate) fn profile_and_bodies_read<'a>(
    operation: DesignExtrudeOperation,
    groups: impl Iterator<Item = &'a DesignConstructionOperandGroup>,
) -> bool {
    let mut profiles = 0_u8;
    let mut has_body = false;
    for group in groups {
        match group.role() {
            DesignOperandRole::PROFILE => {
                profiles = match profiles {
                    0 => 1,
                    _ => 2,
                };
            }
            DesignOperandRole::BODIES_A | DesignOperandRole::BODIES_B => has_body = true,
            _ => {}
        }
    }
    profiles == 1 && (operation == DesignExtrudeOperation::NewBody || has_body)
}

pub(crate) fn start_group_unclosed<'a>(
    scope: &DesignParameterScope,
    face: &DesignConstructionOperandGroup,
    groups: impl Iterator<Item = &'a DesignConstructionOperandGroup>,
) -> bool {
    scope.extrude_prologue().is_some_and(|prologue| {
        prologue.start() == DesignExtrudeStart::FromFace
            && scope.unclosed_group_precedes(face.scope_reference_ordinal)
            && profile_and_bodies_read(prologue.operation(), groups)
    })
}

impl<'a> LimitGroups<'a> {
    pub(crate) fn read(
        scope: &DesignParameterScope,
        prologue: DesignExtrudePrologue,
        groups: impl Iterator<Item = &'a DesignConstructionOperandGroup> + Clone,
    ) -> Self {
        let ordinal = match prologue {
            DesignExtrudePrologue::ReferenceAware {
                first_side_target_ordinal,
                ..
            } => first_side_target_ordinal.map(|target| target.scope_reference_ordinal),
            _ => None,
        };
        let role = |role| {
            move |group: &&DesignConstructionOperandGroup| group.extrude_face_role() == Some(role)
        };
        let shaped = matches!(
            prologue.extent(),
            Some(
                DesignExtrudeExtent::OneSidedToFace
                    | DesignExtrudeExtent::TwoSidedTargetToDistanceOptionZero
                    | DesignExtrudeExtent::TwoSidedToTargetsOptionZero
                    | DesignExtrudeExtent::TwoSidedToTargetsOptionTwo
            )
        );
        let shape = move |group: &&DesignConstructionOperandGroup| {
            shaped
                && Self::shape(group)
                && ordinal.is_none_or(|ordinal| group.scope_reference_ordinal == ordinal)
        };
        let end = role(DesignExtrudeFaceRole::Termination);
        let targeted = !matches!(
            prologue.extent(),
            Some(
                DesignExtrudeExtent::OneSidedDistance
                    | DesignExtrudeExtent::TwoSidedDistance
                    | DesignExtrudeExtent::TwoSidedThroughAll
                    | DesignExtrudeExtent::TwoSidedDistanceThroughAll
                    | DesignExtrudeExtent::TwoSidedThroughAllDistance
                    | DesignExtrudeExtent::SymmetricDistance
                    | DesignExtrudeExtent::SymmetricThroughAll
                    | DesignExtrudeExtent::OneSidedThroughNext
                    | DesignExtrudeExtent::OneSidedThroughAll
            )
        );
        let start = groups
            .clone()
            .filter(role(DesignExtrudeFaceRole::Start))
            .collect::<Vec<_>>();
        let ends = groups
            .clone()
            .filter(|group| targeted && (end(group) || shape(group)))
            .collect::<Vec<_>>();
        let through_all = prologue.extent() == Some(DesignExtrudeExtent::OneSidedThroughAll);
        let start_unclosed = groups
            .clone()
            .find(|group| end(group) || (through_all && Self::shape(group)))
            .is_some_and(|group| start_group_unclosed(scope, group, groups.clone()));
        let start_absent = prologue.start() == DesignExtrudeStart::FromFace
            && start.is_empty()
            && !start_unclosed
            && match prologue.extent() {
                Some(DesignExtrudeExtent::OneSidedToFace) => {
                    matches!(ends[..], [group] if group.extrude_face_role().is_some())
                }
                Some(DesignExtrudeExtent::OneSidedThroughAll) => {
                    groups
                        .filter(|group| group.role() == DesignOperandRole::ROLE_0X5)
                        .count()
                        == 1
                }
                Some(
                    DesignExtrudeExtent::OneSidedDistance | DesignExtrudeExtent::SymmetricDistance,
                ) => {
                    let creates = prologue.operation() == DesignExtrudeOperation::NewBody;
                    scope.unclosed_construction_operand_groups.is_empty()
                        && profile_and_bodies_read(prologue.operation(), groups.clone())
                        && groups.clone().all(|group| match group.role() {
                            DesignOperandRole::PROFILE => true,
                            DesignOperandRole::BODIES_A | DesignOperandRole::BODIES_B => !creates,
                            _ => false,
                        })
                }
                _ => false,
            };
        let second_alone = match ends[..] {
            [group] if scope.extrude_first_target_absent() => Some(group),
            _ => None,
        };
        Self {
            start,
            ends,
            start_absent,
            second_alone,
            second_prefix: scope
                .extrude_side_controls()
                .map_or(0, |controls| controls.second_prefix),
        }
    }

    pub(crate) fn shape(group: &DesignConstructionOperandGroup) -> bool {
        group.role() == DesignOperandRole::ROLE_0X5 && group.extrude_role().is_none()
    }

    pub(crate) fn end(&self) -> Option<&'a DesignConstructionOperandGroup> {
        match self.ends[..] {
            [group] => Some(group),
            _ => None,
        }
    }

    pub(crate) fn two_ends(&self) -> [Option<&'a DesignConstructionOperandGroup>; 2] {
        match self.ends[..] {
            [first, second] => [Some(first), Some(second)],
            _ => [None, None],
        }
    }
}

#[derive(Debug)]
pub(crate) struct Stored<P> {
    pub(crate) value: f64,
    pub(crate) parameter: Option<P>,
}

pub(crate) enum Held<P> {
    Absent,
    Number(f64, P),
    Unread,
}

const TARGET_OFFSETS: [&str; 2] = ["Side1Offset", "Side2Offset"];
const TAPERS: [&str; 2] = ["TaperAngle", "Side2TaperAngle"];

pub(crate) struct Numbers<P> {
    pub(crate) along: Option<Stored<P>>,
    pub(crate) unsigned: bool,
    pub(crate) against: Option<Stored<P>>,
    pub(crate) profile_offset: Option<Stored<P>>,
    pub(crate) offsets: [Option<Stored<P>>; 2],
    pub(crate) tapers: [Option<Stored<P>>; 2],
    pub(crate) unread: Vec<&'static str>,
}

impl<P> Numbers<P> {
    /// The parameter of each role, which `held` reads in millimeters or
    /// radians, else the value of its fixed lane. The two are equal where both
    /// are stored (f3d.md §3.1), and a lane without a sign is the magnitude.
    pub(crate) fn read(
        lanes: Option<&DesignFixedExtrudeParameters>,
        held: impl Fn(&'static str, Quantity) -> Held<P>,
    ) -> Self {
        const EPS_LANE_LENGTH: f64 = 1e-9;
        const EPS_LANE_ANGLE: f64 = 1e-12;
        let mut unread = Vec::new();
        let distance = lanes.and_then(|lanes| lanes.along_distance.as_ref());
        let magnitude = matches!(
            distance,
            Some(DesignFixedExtrudeDistance::DistanceConstruction(_))
        );
        let mut number = |role, quantity, lane: Option<f64>, magnitude: bool| {
            let eps = if quantity == Quantity::ANGLE {
                EPS_LANE_ANGLE
            } else {
                EPS_LANE_LENGTH
            };
            let agrees = |value: f64| {
                let value = if magnitude { value.abs() } else { value };
                lane.is_none_or(|lane| cadmpeg_ir::scalar::scalar_close_at(lane, value, eps))
            };
            match held(role, quantity) {
                Held::Absent => lane.map(|value| Stored {
                    value,
                    parameter: None,
                }),
                Held::Number(value, parameter) if agrees(value) => Some(Stored {
                    value,
                    parameter: Some(parameter),
                }),
                Held::Number(..) | Held::Unread => {
                    unread.push(role);
                    None
                }
            }
        };
        let scalar = |lane: Option<&DesignFixedExtrudeScalar>| lane.map(|lane| lane.value.get());
        let mut length = |role, lane: Option<f64>, magnitude| {
            let lane = lane.map(|value| value * MM_PER_CM);
            number(role, Quantity::LENGTH, lane, magnitude)
        };
        let along = distance.map(|distance| match distance {
            DesignFixedExtrudeDistance::FixedScalar(scalar) => scalar.value.get(),
            DesignFixedExtrudeDistance::DistanceConstruction(scalar) => scalar.value.get(),
        });
        let along = length("AlongDistance", along, magnitude);
        let against = lanes.and_then(|lanes| lanes.against_distance.as_ref());
        let against = length(
            "AgainstDistance",
            against.map(|lane| lane.value.get()),
            false,
        );
        let mut offset = |role, lane| length(role, scalar(lane), false);
        let profile_offset = offset(
            "ProfileOffset",
            lanes.and_then(|lanes| lanes.profile_offset.as_ref()),
        );
        let offsets = [
            offset(
                TARGET_OFFSETS[0],
                lanes.and_then(|lanes| lanes.side_one_offset.as_ref()),
            ),
            offset(
                TARGET_OFFSETS[1],
                lanes.and_then(|lanes| lanes.side_two_offset.as_ref()),
            ),
        ];
        let mut taper = |role, lane| {
            number(role, Quantity::ANGLE, scalar(lane), false).filter(|taper| taper.value != 0.0)
        };
        let tapers = [
            taper(
                TAPERS[0],
                lanes.and_then(|lanes| lanes.taper_angle.as_ref()),
            ),
            taper(
                TAPERS[1],
                lanes.and_then(|lanes| lanes.side_two_taper_angle.as_ref()),
            ),
        ];
        Self {
            unsigned: magnitude
                && along
                    .as_ref()
                    .is_some_and(|along| along.parameter.is_none()),
            along,
            against,
            profile_offset,
            offsets,
            tapers,
            unread,
        }
    }
}

pub(crate) enum StoredEnd<'a, P> {
    Origin,
    Distance {
        number: Option<&'a Stored<P>>,
        sign: f64,
        side: usize,
    },
    Target {
        group: Option<&'a DesignConstructionOperandGroup>,
        side: usize,
    },
    Next,
    ThroughAll,
}

impl<P> StoredEnd<'_, P> {
    fn distance(&self) -> Option<f64> {
        match self {
            Self::Origin => Some(0.0),
            Self::Distance { number, sign, .. } => number.map(|number| sign * number.value),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Sides {
    One,
    Symmetric,
    Two,
    Second,
    Same,
    Ahead { last: usize },
}

pub(crate) enum StoredExtent<'a, P> {
    Unread,
    Between {
        start: StoredEnd<'a, P>,
        end: StoredEnd<'a, P>,
        sides: Sides,
    },
    Symmetric {
        distance: Option<&'a Stored<P>>,
        sign: f64,
        measure: Option<SymmetricMeasure>,
    },
}

pub(crate) struct StoredSides<'a, P> {
    pub(crate) reversed: Option<bool>,
    pub(crate) extent: StoredExtent<'a, P>,
}

impl<'a, P> StoredSides<'a, P> {
    pub(crate) fn read(
        prologue: DesignExtrudePrologue,
        numbers: &'a Numbers<P>,
        limits: &LimitGroups<'a>,
    ) -> Self {
        use DesignExtrudeExtent as Form;
        let stored = prologue.direction_reversed();
        let signed = numbers.along.as_ref().filter(|_| !numbers.unsigned);
        let by_distance = match signed {
            Some(_) if stored => None,
            Some(along) => Some(along.value < 0.0),
            None => Some(stored),
        };
        let sign = match signed {
            Some(_) if by_distance == Some(true) => -1.0,
            _ => 1.0,
        };
        let along = || StoredEnd::Distance {
            number: numbers.along.as_ref(),
            sign,
            side: 0,
        };
        let target = |group, side| StoredEnd::Target { group, side };
        let between = |reversed, start, end, sides| Self {
            reversed,
            extent: StoredExtent::Between { start, end, sides },
        };
        let through = StoredEnd::ThroughAll;
        match prologue.extent() {
            None => Self {
                reversed: Some(stored),
                extent: StoredExtent::Unread,
            },
            Some(Form::OneSidedDistance) => {
                between(by_distance, StoredEnd::Origin, along(), Sides::One)
            }
            Some(Form::TwoSidedDistance) => Self::two_distances(numbers, stored),
            // The second side is read as through all against the profile normal, so a
            // distance on its side is where the travel starts (DR-4208). With a control
            // prefix it goes through all against the first side.
            Some(Form::TwoSidedDistanceThroughAll) if sign < 0.0 && limits.second_prefix == 0 => {
                let start = StoredEnd::Distance {
                    number: numbers.along.as_ref(),
                    sign: 1.0,
                    side: 0,
                };
                between(by_distance, start, through, Sides::Same)
            }
            Some(Form::TwoSidedDistanceThroughAll) => {
                between(by_distance, through, along(), Sides::Two)
            }
            Some(Form::TwoSidedThroughAllDistance) => {
                Self::through_all_and_distance(numbers, stored)
            }
            Some(Form::TwoSidedDistanceToFace | Form::TwoSidedDistanceToFaceControlOne) => {
                between(by_distance, target(limits.end(), 1), along(), Sides::Two)
            }
            Some(Form::TwoSidedThroughAllToFace) => {
                between(Some(stored), target(limits.end(), 1), through, Sides::Two)
            }
            Some(Form::TwoSidedTargetToDistanceOptionZero) => {
                let number = numbers.along.as_ref().or(numbers.against.as_ref());
                let start = match number {
                    Some(number) if number.value == 0.0 => StoredEnd::Origin,
                    _ => StoredEnd::Distance {
                        number,
                        sign: number.map_or(1.0, |number| number.value.signum()),
                        side: 1,
                    },
                };
                between(Some(stored), start, target(limits.end(), 0), Sides::Two)
            }
            Some(
                Form::TwoSidedToTargetsOptionZero
                | Form::TwoSidedToTargetsOptionTwo
                | Form::TwoSidedToFaces,
            ) if limits.second_alone.is_some() => between(
                Some(!stored),
                StoredEnd::Origin,
                target(limits.second_alone, 1),
                Sides::One,
            ),
            Some(
                Form::TwoSidedToTargetsOptionZero
                | Form::TwoSidedToTargetsOptionTwo
                | Form::TwoSidedToFaces,
            ) => {
                let [first, second] = limits.two_ends();
                between(
                    Some(stored),
                    target(second, 1),
                    target(first, 0),
                    Sides::Two,
                )
            }
            Some(Form::SymmetricDistance) => Self {
                reversed: by_distance,
                extent: StoredExtent::Symmetric {
                    distance: numbers.along.as_ref(),
                    sign,
                    measure: symmetric_measure(prologue),
                },
            },
            Some(Form::TwoSidedThroughAll) => {
                between(Some(stored), StoredEnd::ThroughAll, through, Sides::Two)
            }
            Some(Form::SymmetricThroughAll) => between(
                Some(stored),
                StoredEnd::ThroughAll,
                through,
                Sides::Symmetric,
            ),
            Some(Form::OneSidedToFace) => {
                let end = target(limits.end(), 0);
                between(Some(stored), StoredEnd::Origin, end, Sides::One)
            }
            Some(Form::OneSidedThroughNext) => {
                between(Some(stored), StoredEnd::Origin, StoredEnd::Next, Sides::One)
            }
            Some(Form::OneSidedThroughAll) => {
                between(Some(stored), StoredEnd::Origin, through, Sides::One)
            }
        }
    }

    /// The first side goes through all along the travel. The second side ends at
    /// `AgainstDistance` against the profile normal, which can lie on the side of
    /// the travel.
    fn through_all_and_distance(numbers: &'a Numbers<P>, stored: bool) -> Self {
        let number = numbers.against.as_ref();
        let sign = if stored { -1.0 } else { 1.0 };
        let same = number.is_some_and(|number| sign * number.value < 0.0);
        Self {
            reversed: Some(stored),
            extent: StoredExtent::Between {
                start: StoredEnd::Distance {
                    number,
                    sign,
                    side: 1,
                },
                end: StoredEnd::ThroughAll,
                sides: if same { Sides::Same } else { Sides::Two },
            },
        }
    }

    fn two_distances(numbers: &'a Numbers<P>, stored: bool) -> Self {
        let value = |number: &Option<Stored<P>>| number.as_ref().map_or(0.0, |number| number.value);
        let (a, b) = (value(&numbers.along), value(&numbers.against));
        let side = |value: f64| if value < 0.0 { -1.0 } else { 1.0 };
        let same = a * b < 0.0;
        let second = (same && a.abs() < b.abs()) || (a == 0.0 && b != 0.0);
        let sense = if second { side(-b) } else { side(a) };
        let end = |side: usize, sign| StoredEnd::Distance {
            number: [&numbers.along, &numbers.against][side].as_ref(),
            sign,
            side,
        };
        let (start, end) = if second {
            (end(0, -sense), end(1, -sense))
        } else {
            (end(1, sense), end(0, sense))
        };
        let reversed = if numbers.unsigned {
            Some((sense < 0.0) != stored)
        } else {
            (!stored).then_some(sense < 0.0)
        };
        Self {
            reversed,
            extent: StoredExtent::Between {
                start,
                end,
                sides: match (same, second) {
                    (true, _) => Sides::Same,
                    (false, true) => Sides::Second,
                    (false, false) => Sides::Two,
                },
            },
        }
    }
}

fn symmetric_measure(prologue: DesignExtrudePrologue) -> Option<SymmetricMeasure> {
    match prologue.distance_tail()?.measurement {
        DesignExtrudeMeasurement::EachSide => Some(SymmetricMeasure::PerSide),
        DesignExtrudeMeasurement::WholeTravel => Some(SymmetricMeasure::Total),
        DesignExtrudeMeasurement::Sided => None,
    }
}

fn held(parameters: &[&DesignParameter], role: &str, quantity: Quantity) -> Held<()> {
    let mut held = parameters
        .iter()
        .filter(|parameter| parameter.source_kind() == role);
    let Some(parameter) = held.next() else {
        return Held::Absent;
    };
    let value = if quantity == Quantity::ANGLE {
        design_angle(parameter).map(cadmpeg_ir::scalar::Angle::get)
    } else {
        design_length(parameter).map(cadmpeg_ir::scalar::Length::get)
    };
    match (value, held.next()) {
        (Some(value), None) => Held::Number(value, ()),
        _ => Held::Unread,
    }
}

/// The travel of `scope`, whose groups are `groups` and whose parameters are
/// `parameters`. The travel guesses what a symmetric distance measures where
/// the record does not state it (DR-78).
pub(crate) fn read<'a>(
    scope: &DesignParameterScope,
    groups: impl Iterator<Item = &'a DesignConstructionOperandGroup> + Clone,
    parameters: &[&DesignParameter],
) -> Option<ExtrudeTravel> {
    let prologue = scope.extrude_prologue()?;
    let limits = LimitGroups::read(scope, prologue, groups);
    let numbers = Numbers::read(scope.fixed_extrude_parameters(), |role, quantity| {
        held(parameters, role, quantity)
    });
    let StoredSides { reversed, extent } = StoredSides::read(prologue, &numbers, &limits);
    let mut start = start(prologue, &limits, &numbers);
    let distance = |length: f64, drafted| match drafted {
        Some(drafted) if length != 0.0 => TravelEnd::Distance {
            length: length.abs(),
            drafted,
        },
        _ => TravelEnd::Unread,
    };
    let states = |role| !numbers.unread.contains(&role);
    let drafted = |side: usize| states(TAPERS[side]).then(|| numbers.tapers[side].is_some());
    let travel_end = |end: &StoredEnd<'_, ()>| match end {
        StoredEnd::Distance {
            number: Some(number),
            side,
            ..
        } => distance(number.value, drafted(*side)),
        StoredEnd::Target {
            group: Some(group),
            side,
        } if group.extrude_face_role().is_some() => TravelEnd::Faces {
            group: group.id.clone(),
            offset: states(TARGET_OFFSETS[*side]).then(|| {
                numbers.offsets[*side]
                    .as_ref()
                    .map_or(0.0, |offset| offset.value)
            }),
        },
        StoredEnd::Target { group: Some(_), .. } | StoredEnd::Next => TravelEnd::Material,
        StoredEnd::ThroughAll => TravelEnd::ThroughAll,
        StoredEnd::Distance { number: None, .. }
        | StoredEnd::Target { group: None, .. }
        | StoredEnd::Origin => TravelEnd::Unread,
    };
    let sides = match &extent {
        StoredExtent::Unread => TravelSides::Unread,
        StoredExtent::Symmetric {
            distance: length,
            measure,
            ..
        } => {
            let each_side = match measure {
                Some(measure) => *measure == SymmetricMeasure::PerSide,
                None => {
                    let indexed = length.is_some_and(|length| length.parameter.is_some());
                    scope.assumes_symmetric_distance_each_side(indexed)
                        || prologue.side_extent_discriminators() == Some([1, 1])
                }
            };
            let sides = if each_side { 2.0 } else { 1.0 };
            let total = length.map_or(0.0, |length| sides * length.value);
            TravelSides::Symmetric(distance(total, drafted(0)))
        }
        StoredExtent::Between {
            start: near,
            end: far,
            sides,
        } => match sides {
            Sides::Symmetric => TravelSides::Symmetric(travel_end(far)),
            Sides::One => TravelSides::One(travel_end(far)),
            Sides::Two | Sides::Second if near.distance() == Some(0.0) => {
                TravelSides::One(travel_end(far))
            }
            Sides::Two => TravelSides::Two(travel_end(far), travel_end(near)),
            Sides::Second | Sides::Ahead { .. } => TravelSides::Unread,
            Sides::Same => {
                let near = near.distance().map_or(0.0, |distance| -distance);
                let plane = match start {
                    TravelStart::ProfilePlane => Some(0.0),
                    TravelStart::Offset(offset) => Some(offset),
                    _ => None,
                };
                start = plane
                    .zip(reversed)
                    .map_or(TravelStart::Unread, |(plane, reversed)| {
                        TravelStart::Offset(plane + if reversed { -near } else { near })
                    });
                let drafted = drafted(0)
                    .zip(drafted(1))
                    .map(|(first, second)| first || second);
                TravelSides::One(match far {
                    StoredEnd::ThroughAll => TravelEnd::ThroughAll,
                    _ => distance(far.distance().unwrap_or(0.0) - near, drafted),
                })
            }
        },
    };
    Some(ExtrudeTravel {
        operation: prologue.operation(),
        reversed,
        start,
        sides,
    })
}

fn start(
    prologue: DesignExtrudePrologue,
    limits: &LimitGroups<'_>,
    numbers: &Numbers<()>,
) -> TravelStart {
    let offset = numbers.profile_offset.as_ref().map(|offset| offset.value);
    match (prologue.start(), limits.start.as_slice(), offset) {
        (DesignExtrudeStart::ProfilePlane, [], None)
            if !numbers.unread.contains(&"ProfileOffset") =>
        {
            TravelStart::ProfilePlane
        }
        (DesignExtrudeStart::OffsetProfilePlane, [], Some(offset)) => TravelStart::Offset(offset),
        (DesignExtrudeStart::FromFace, [], Some(offset)) if limits.start_absent => {
            TravelStart::Offset(offset)
        }
        (DesignExtrudeStart::FromFace, [group], Some(offset)) => TravelStart::Faces {
            group: group.id.clone(),
            offset,
        },
        _ => TravelStart::Unread,
    }
}

#[cfg(test)]
mod tests;
