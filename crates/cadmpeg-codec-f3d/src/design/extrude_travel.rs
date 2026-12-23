// SPDX-License-Identifier: Apache-2.0
//! The travel of an extrusion, by the records of its scope.

use crate::design::face_resolve::design_angle;
use crate::design::parameters::design_length;
use crate::records::feature::extrude::{
    DesignExtrudeExtent, DesignExtrudeMeasurement, DesignExtrudeOperation, DesignExtrudePrologue,
    DesignExtrudeStart,
};
use crate::records::feature::fixed_parameters::{
    DesignFixedExtrudeDistance, DesignFixedExtrudeScalar,
};
use crate::records::feature::scope::DesignParameterScope;
use crate::records::parameters::DesignParameter;
use crate::records::topology::construction::DesignConstructionOperandGroup;
use crate::records::topology::extrude_selection::{DesignExtrudeFaceRole, DesignOperandRole};

const MM_PER_CM: f64 = 10.0;

/// How an extrusion travels from the plane of its profile. Lengths are in
/// millimeters.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ExtrudeTravel {
    pub(crate) operation: DesignExtrudeOperation,
    /// Whether the travel runs against the normal of the profile.
    pub(crate) reversed: Option<bool>,
    pub(crate) start: TravelStart,
    pub(crate) sides: TravelSides,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum TravelStart {
    ProfilePlane,
    /// A plane at a distance along the normal of the profile.
    Offset(f64),
    /// The faces of a group, at a distance along the travel.
    Faces {
        group: String,
        offset: f64,
    },
    Unread,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum TravelSides {
    One(TravelEnd),
    Two(TravelEnd, TravelEnd),
    /// One side that the plane of the profile halves.
    Symmetric(TravelEnd),
    Unread,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum TravelEnd {
    Distance {
        length: f64,
        drafted: bool,
    },
    /// The faces of a group, at a distance along the travel.
    Faces {
        group: String,
        offset: f64,
    },
    /// A shape, or the next material.
    Material,
    ThroughAll,
    Unread,
}

impl ExtrudeTravel {
    /// The direction of the travel along the normal of the profile.
    pub(crate) fn sign(&self) -> Option<f64> {
        self.reversed
            .map(|reversed| if reversed { -1.0 } else { 1.0 })
    }
}

impl TravelEnd {
    /// The distance of an end that no draft changes.
    pub(crate) fn blind(&self) -> Option<f64> {
        match self {
            Self::Distance {
                length,
                drafted: false,
            } => Some(*length),
            _ => None,
        }
    }

    fn limited(&self) -> bool {
        matches!(self, Self::Faces { .. } | Self::Material)
    }
}

impl TravelSides {
    /// Whether the geometry of a target ends a side.
    pub(crate) fn limited(&self) -> bool {
        match self {
            Self::One(end) | Self::Symmetric(end) => end.limited(),
            Self::Two(first, second) => first.limited() || second.limited(),
            Self::Unread => false,
        }
    }
}

/// The groups that an extrusion selects as its start and its ends.
pub(crate) struct LimitGroups<'a> {
    pub(crate) start: Vec<&'a DesignConstructionOperandGroup>,
    pub(crate) ends: Vec<&'a DesignConstructionOperandGroup>,
    /// Whether the start group is one that does not close.
    pub(crate) start_unclosed: bool,
}

/// Whether `groups`, the groups of an extrusion or a sweep, hold its one
/// profile and the bodies that its operation needs.
pub(crate) fn profile_and_bodies_read<'a>(
    operation: DesignExtrudeOperation,
    groups: impl Iterator<Item = &'a DesignConstructionOperandGroup>,
) -> bool {
    let (mut profiles, mut bodies) = (0_usize, 0_usize);
    for group in groups {
        match group.role() {
            DesignOperandRole::PROFILE => profiles += 1,
            DesignOperandRole::BODIES_A | DesignOperandRole::BODIES_B => bodies += 1,
            _ => {}
        }
    }
    profiles == 1 && (operation == DesignExtrudeOperation::NewBody || bodies != 0)
}

/// Whether the start group of `scope`, an extrusion from a face, does not
/// close, where `face` is the first of its `groups` that ends the extent. A
/// group that does not close before `face` can also be the profile or the body
/// group, unless these are read.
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
    /// The limits among `groups`, the groups of `scope`.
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
        let start_unclosed = start.is_empty()
            && groups
                .clone()
                .find(end)
                .is_some_and(|face| start_group_unclosed(scope, face, groups.clone()));
        Self {
            start,
            ends: groups
                .filter(|group| targeted && (end(group) || shape(group)))
                .collect(),
            start_unclosed,
        }
    }

    /// Whether `group` selects bodies that can end an extrusion.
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

/// The numbers that a scope stores, each by its parameter, else by its lane.
struct Measures<'a> {
    parameters: &'a [&'a DesignParameter],
    lanes: Option<&'a crate::records::feature::fixed_parameters::DesignFixedExtrudeParameters>,
}

impl Measures<'_> {
    fn parameter(&self, role: &str) -> Option<&DesignParameter> {
        let mut held = self
            .parameters
            .iter()
            .filter(|parameter| parameter.source_kind() == role);
        let parameter = held.next()?;
        held.next().is_none().then_some(parameter)
    }

    fn length(&self, role: &str, lane: Option<f64>) -> Option<f64> {
        let parameter = self.parameter(role).and_then(design_length);
        parameter
            .map(cadmpeg_ir::scalar::Length::get)
            .or(lane.map(|lane| lane * MM_PER_CM))
    }

    fn drafted(&self, role: &str, lane: Option<&DesignFixedExtrudeScalar>) -> bool {
        let parameter = self.parameter(role).and_then(design_angle);
        parameter
            .map(cadmpeg_ir::scalar::Angle::get)
            .or(lane.map(|lane| lane.value.get()))
            .is_some_and(|angle| angle != 0.0)
    }

    /// The distance of the first side, and whether its sign states its side.
    fn along(&self) -> Option<(f64, bool)> {
        let lane = self.lanes.and_then(|lanes| lanes.along_distance.as_ref());
        let (value, signed) = match lane {
            Some(DesignFixedExtrudeDistance::FixedScalar(lane)) => (Some(lane.value.get()), true),
            Some(DesignFixedExtrudeDistance::DistanceConstruction(lane)) => (
                Some(lane.value.get()),
                self.parameter("AlongDistance").is_some(),
            ),
            None => (None, true),
        };
        Some((self.length("AlongDistance", value)?, signed))
    }

    fn against(&self) -> Option<f64> {
        let lane = self.lanes.and_then(|lanes| lanes.against_distance.as_ref());
        self.length("AgainstDistance", lane.map(|lane| lane.value.get()))
    }

    fn profile_offset(&self) -> Option<f64> {
        let lane = self.lanes.and_then(|lanes| lanes.profile_offset.as_ref());
        self.length("ProfileOffset", lane.map(|lane| lane.value.get()))
    }

    fn offsets(&self) -> [Option<f64>; 2] {
        let side = |role, lane: Option<&DesignFixedExtrudeScalar>| {
            self.length(role, lane.map(|lane| lane.value.get()))
        };
        [
            side(
                "Side1Offset",
                self.lanes.and_then(|lanes| lanes.side_one_offset.as_ref()),
            ),
            side(
                "Side2Offset",
                self.lanes.and_then(|lanes| lanes.side_two_offset.as_ref()),
            ),
        ]
    }

    fn drafts(&self) -> [bool; 2] {
        [
            self.drafted(
                "TaperAngle",
                self.lanes.and_then(|lanes| lanes.taper_angle.as_ref()),
            ),
            self.drafted(
                "Side2TaperAngle",
                self.lanes
                    .and_then(|lanes| lanes.side_two_taper_angle.as_ref()),
            ),
        ]
    }
}

/// The travel of `scope`, whose groups are `groups` and whose parameters are
/// `parameters`.
pub(crate) fn read<'a>(
    scope: &DesignParameterScope,
    groups: impl Iterator<Item = &'a DesignConstructionOperandGroup> + Clone,
    parameters: &[&DesignParameter],
) -> Option<ExtrudeTravel> {
    use DesignExtrudeExtent as Form;
    let prologue = scope.extrude_prologue()?;
    let limits = LimitGroups::read(scope, prologue, groups);
    let measures = Measures {
        parameters,
        lanes: scope.fixed_extrude_parameters(),
    };
    let along = measures.along();
    let drafts = measures.drafts();
    let offsets = measures.offsets();
    let mut start = start(prologue, &limits, &measures);
    let mut reversed = match (along, prologue.extent()) {
        (
            Some((along, true)),
            Some(
                Form::OneSidedDistance
                | Form::TwoSidedDistance
                | Form::TwoSidedDistanceThroughAll
                | Form::TwoSidedDistanceToFace
                | Form::TwoSidedDistanceToFaceControlOne
                | Form::SymmetricDistance,
            ),
        ) => (!prologue.direction_reversed()).then_some(along < 0.0),
        _ => Some(prologue.direction_reversed()),
    };
    let distance = |length: Option<f64>, drafted| match length {
        Some(length) if length != 0.0 => TravelEnd::Distance {
            length: length.abs(),
            drafted,
        },
        _ => TravelEnd::Unread,
    };
    let first = || distance(along.map(|(along, _)| along), drafts[0]);
    let target = |group: Option<&DesignConstructionOperandGroup>, side: usize| match group {
        Some(group) if group.extrude_face_role().is_some() => TravelEnd::Faces {
            group: group.id.clone(),
            offset: offsets[side].unwrap_or(0.0),
        },
        Some(_) => TravelEnd::Material,
        None => TravelEnd::Unread,
    };
    let sides = match prologue.extent() {
        None => TravelSides::Unread,
        Some(Form::OneSidedDistance) => TravelSides::One(first()),
        Some(Form::TwoSidedDistance) => {
            let along = along.map(|(along, _)| along);
            let (one, two) = match (along, measures.against()) {
                (Some(along), Some(against)) => (along, against),
                _ => (0.0, 0.0),
            };
            if one == 0.0 && two == 0.0 {
                TravelSides::Unread
            } else if one == 0.0 {
                // A positive `AgainstDistance` travels against the normal.
                reversed = reversed.map(|_| two > 0.0);
                TravelSides::One(distance(Some(two), drafts[1]))
            } else if two == 0.0 {
                TravelSides::One(first())
            } else if (one < 0.0) == (two < 0.0) {
                TravelSides::Two(first(), distance(Some(two), drafts[1]))
            } else {
                // Both ends lie on one side of the plane of the profile.
                let (near, far) = if one.abs() < two.abs() {
                    (one, -two)
                } else {
                    (-two, one)
                };
                reversed = reversed.map(|_| far < 0.0);
                start = match start {
                    TravelStart::ProfilePlane => TravelStart::Offset(near),
                    _ => TravelStart::Unread,
                };
                TravelSides::One(distance(Some(far - near), drafts[0] || drafts[1]))
            }
        }
        Some(Form::TwoSidedDistanceThroughAll) => TravelSides::Two(first(), TravelEnd::ThroughAll),
        Some(Form::TwoSidedDistanceToFace | Form::TwoSidedDistanceToFaceControlOne) => {
            TravelSides::Two(first(), target(limits.end(), 1))
        }
        Some(Form::TwoSidedThroughAllToFace) => {
            TravelSides::Two(TravelEnd::ThroughAll, target(limits.end(), 1))
        }
        Some(Form::TwoSidedTargetToDistanceOptionZero) => {
            let length = along.map(|(along, _)| along).or_else(|| measures.against());
            match length {
                Some(0.0) => TravelSides::One(target(limits.end(), 0)),
                length => TravelSides::Two(target(limits.end(), 0), distance(length, drafts[1])),
            }
        }
        Some(
            Form::TwoSidedToTargetsOptionZero
            | Form::TwoSidedToTargetsOptionTwo
            | Form::TwoSidedToFaces,
        ) => {
            let [one, two] = limits.two_ends();
            TravelSides::Two(target(one, 0), target(two, 1))
        }
        Some(Form::SymmetricDistance) => {
            let each_side = match prologue.distance_tail() {
                Some(tail) => tail.measurement == DesignExtrudeMeasurement::EachSide,
                None => {
                    let indexed = measures.parameter("AlongDistance").is_some();
                    scope.assumes_symmetric_distance_each_side(indexed)
                        || prologue.side_extent_discriminators() == Some([1, 1])
                }
            };
            let total = along.map(|(along, _)| if each_side { 2.0 * along } else { along });
            TravelSides::Symmetric(distance(total, drafts[0]))
        }
        Some(Form::TwoSidedThroughAll) => {
            TravelSides::Two(TravelEnd::ThroughAll, TravelEnd::ThroughAll)
        }
        Some(Form::SymmetricThroughAll) => TravelSides::Symmetric(TravelEnd::ThroughAll),
        Some(Form::OneSidedToFace) => TravelSides::One(target(limits.end(), 0)),
        Some(Form::OneSidedThroughNext) => TravelSides::One(TravelEnd::Material),
        Some(Form::OneSidedThroughAll) => TravelSides::One(TravelEnd::ThroughAll),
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
    measures: &Measures<'_>,
) -> TravelStart {
    let offset = measures.profile_offset();
    match (prologue.start(), limits.start.as_slice(), offset) {
        (DesignExtrudeStart::ProfilePlane, [], None) => TravelStart::ProfilePlane,
        (DesignExtrudeStart::OffsetProfilePlane, [], Some(offset)) => TravelStart::Offset(offset),
        (DesignExtrudeStart::FromFace, [], Some(offset))
            if !limits.start_unclosed
                && prologue.extent() == Some(DesignExtrudeExtent::OneSidedToFace)
                && limits
                    .end()
                    .is_some_and(|group| group.extrude_face_role().is_some()) =>
        {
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
