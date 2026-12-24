// SPDX-License-Identifier: Apache-2.0
//! Extrusions in the v11 design layer (§6.3).

mod at_target;
mod chain;
mod target_side;

use cadmpeg_ir::design::construction::{
    kinds, Construction, InputRole, PlaneValue, Relation, ScalarDimension, Subject,
};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::design::names::NativeNameValue;
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::ops::swept::{
    DraftNeutral, Extrude, ExtrudeDirection, ExtrudeDraft, ExtrudeOrigin, HoleDraft,
};
use cadmpeg_ir::design::options::{
    BodyForm, LimitOffset, NativeOption, NativeOptions, SymmetricMeasure, Targets, Thickness,
    ThinWall, WallSide,
};
use cadmpeg_ir::design::parameter::ParameterValue;
use cadmpeg_ir::design::selection::{
    NativeOwner, Ordered, OrderedSelection, PickTarget, Picked, Picks,
};
use cadmpeg_ir::design::units::{Quantity, ValueKind};
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{Angle, Length};
use cadmpeg_ir::units::FinitePoint3;

use super::body::{input, names_bodies, output, Source, MM_PER_CM, TARGET_BODIES};
use super::pattern::has_role;
use super::read::sketch_operands;
use crate::design::decode::scopes::extrude::walls::stores_wall_block;
use crate::design::extrude_travel::LimitGroups;
use crate::loss::F3dLossCode;
use crate::records::feature::extrude::{
    DesignExtrudeExtent, DesignExtrudeMeasurement, DesignExtrudeOperation, DesignExtrudePrologue,
    DesignExtrudeSideControls, DesignExtrudeStart, DesignExtrudeWallLocation, DesignExtrudeWalls,
};
use crate::records::feature::fixed_parameters::{
    DesignFixedExtrudeDistance, DesignFixedExtrudeScalar,
};
use crate::records::feature::scope::DesignExtrudeScope;
use crate::records::topology::construction::DesignConstructionOperandGroup;
use crate::records::topology::extrude_selection::DesignExtrudeFaceRole;
use chain::wall_sides;

type Group = DesignConstructionOperandGroup;

/// A stored number, and the parameter that states it.
struct Measure {
    value: f64,
    parameter: Option<ParameterId>,
}

impl Measure {
    /// The number with its sign times `sign`.
    fn times<T>(&self, sign: f64, literal: impl Fn(f64) -> Option<T>) -> Option<Dimension<T>> {
        match &self.parameter {
            Some(id) if sign < 0.0 => Some(Dimension::Negated(id.clone())),
            Some(id) => Some(Dimension::Parameter(id.clone())),
            None => literal(self.value * sign).map(Dimension::Literal),
        }
    }

    fn length(&self, sign: f64) -> Option<Dimension<Length>> {
        self.times(sign, Length::new)
    }

    fn angle(&self, sign: f64) -> Option<Dimension<Angle>> {
        self.times(sign, Angle::new)
    }
}

/// The parameter of the stored role `role`, else the value of its fixed lane.
/// The two are equal where both are stored (f3d.md §3.1).
fn measure(
    role: &'static str,
    quantity: Quantity,
    lane: Option<f64>,
    source: &mut Source<'_>,
) -> Option<Measure> {
    const EPS_LANE_LENGTH: f64 = 1e-9;
    const EPS_LANE_ANGLE: f64 = 1e-12;
    let eps = if quantity == Quantity::ANGLE {
        EPS_LANE_ANGLE
    } else {
        EPS_LANE_LENGTH
    };
    let parameter = match source.held(role).as_slice() {
        [] => {
            return lane.map(|value| Measure {
                value,
                parameter: None,
            })
        }
        [parameter] if parameter.kind == Some(ValueKind::Quantity(quantity)) => Some(*parameter),
        _ => None,
    };
    let number = parameter.and_then(|parameter| match &parameter.value {
        Some(ParameterValue::Number(value)) => Some(Measure {
            value: value.get(),
            parameter: Some(parameter.id.clone()),
        }),
        _ => None,
    });
    let read = number.filter(|number| lane.is_none_or(|lane| (lane - number.value).abs() <= eps));
    if read.is_none() {
        source.unstated(role);
    }
    read
}

/// The roles of the parameters that an extrusion reads.
const ROLES: [&str; 7] = [
    "AlongDistance",
    "AgainstDistance",
    "ProfileOffset",
    "Side1Offset",
    "Side2Offset",
    "TaperAngle",
    "Side2TaperAngle",
];

const WALLS: [&str; 2] = ["Side1WallThickness", "Side2WallThickness"];

const EPS_PARALLEL: f64 = 1e-9;

/// The numbers that an extrusion stores.
struct Measures {
    along: Option<Measure>,
    /// The stored distance is a magnitude, and the prologue gives its side.
    unsigned: bool,
    against: Option<Measure>,
    profile_offset: Option<Measure>,
    offsets: [Option<Measure>; 2],
    /// The tapers that are not 0.
    tapers: [Option<Measure>; 2],
}

impl Measures {
    fn read(stored: &DesignExtrudeScope, source: &mut Source<'_>) -> Self {
        let fixed = stored.fixed_extrude_parameters.as_ref();
        let mut length = |role, lane: Option<f64>| {
            measure(
                role,
                Quantity::LENGTH,
                lane.map(|value| value * MM_PER_CM),
                source,
            )
        };
        let scalar = |lane: Option<&DesignFixedExtrudeScalar>| lane.map(|lane| lane.value.get());
        let distance = fixed.and_then(|fixed| fixed.along_distance.as_ref());
        let along = length(
            "AlongDistance",
            distance.map(|distance| match distance {
                DesignFixedExtrudeDistance::FixedScalar(scalar) => scalar.value.get(),
                DesignFixedExtrudeDistance::DistanceConstruction(scalar) => scalar.value.get(),
            }),
        );
        let against = length(
            "AgainstDistance",
            fixed
                .and_then(|fixed| fixed.against_distance.as_ref())
                .map(|lane| lane.value.get()),
        );
        let profile_offset = length(
            "ProfileOffset",
            scalar(fixed.and_then(|fixed| fixed.profile_offset.as_ref())),
        );
        let offsets = [
            length(
                "Side1Offset",
                scalar(fixed.and_then(|fixed| fixed.side_one_offset.as_ref())),
            ),
            length(
                "Side2Offset",
                scalar(fixed.and_then(|fixed| fixed.side_two_offset.as_ref())),
            ),
        ];
        let mut taper = |role, lane| {
            measure(role, Quantity::ANGLE, scalar(lane), source).filter(|taper| taper.value != 0.0)
        };
        let tapers = [
            taper(
                "TaperAngle",
                fixed.and_then(|fixed| fixed.taper_angle.as_ref()),
            ),
            taper(
                "Side2TaperAngle",
                fixed.and_then(|fixed| fixed.side_two_taper_angle.as_ref()),
            ),
        ];
        Self {
            unsigned: along
                .as_ref()
                .is_some_and(|along| along.parameter.is_none())
                && matches!(
                    distance,
                    Some(DesignFixedExtrudeDistance::DistanceConstruction(_))
                ),
            along,
            against,
            profile_offset,
            offsets,
            tapers,
        }
    }
}

/// Which stored side the end of the span is.
#[derive(Clone, Copy, PartialEq)]
enum Sides {
    /// The span has one stored side.
    One,
    /// Both sides of the span are the one stored side.
    Symmetric,
    /// The end is the first side and the start is the second.
    Two,
    /// The end is the second side, and the first side has no extent.
    Second,
    /// Both stored distances lie on one side of the origin.
    Same,
    /// The targets of both stored sides lie on one side of the origin. The end
    /// is the target of the side `last`, and the start that of the other side.
    Ahead { last: usize },
}

struct Extent {
    reversed: Option<bool>,
    span: Option<Span<Length>>,
    sides: Sides,
}

pub(super) fn extrude(
    stored: &DesignExtrudeScope,
    source: &mut Source<'_>,
    losses: &mut Vec<LossNote>,
) -> Option<FeatureOperation> {
    let prologue = stored.extrude_prologue?;
    let measures = Measures::read(stored, source);
    let groups = source.read.groups(source.scope).iter().copied();
    let faces = LimitGroups::read(prologue, groups);
    let mut native_options = NativeOptions::new();
    if crate::design::decode::scopes::extrude::assumes_tapered_through_all(prologue) {
        native_options.insert(
            cadmpeg_ir::codec_name!("f3d:through_all_target_option"),
            NativeOption::Integer(Dimension::Literal(1)),
        );
    }
    let profile = profile(source);
    let Extent {
        reversed,
        span,
        sides,
    } = extent(
        prologue,
        &measures,
        &faces,
        &mut native_options,
        source,
        losses,
    );
    if reversed.is_none() {
        source.unstated("the direction");
    }
    if span.is_none() {
        source.unstated("the extent");
    }
    let sign = if reversed == Some(true) { -1.0 } else { 1.0 };
    let origin = origin(prologue, &measures, &faces, sign, source, losses);
    assumptions(prologue, source, losses);
    walls_behind_opaque_word(prologue, stored.extrude_walls.as_ref(), source, losses);
    if let Some(controls) = stored.extrude_side_controls {
        side_controls(controls, prologue, source, &mut native_options, losses);
        if (controls.second_prefix, controls.second) != (0, 0)
            && stored.extrude_walls.is_some_and(|walls| walls.thin)
        {
            losses.push(F3dLossCode::FeatureExtrudeSideControlAssumed.note(format!(
                "Extrude {} assumes that its thin-wall block keeps its place behind the nonzero control fields of the second side (DR-4208).",
                source.feature
            )));
        }
    }
    unused(prologue, &measures, &faces, source);
    at_target::charge(stored, span.as_ref(), source, losses);
    if let Some(Span::Between { start, end }) = &span {
        if [start, end]
            .iter()
            .any(|limit| matches!(***limit, Limit::ToGeometry { .. }))
        {
            match extent_word(prologue) {
                Some(word) => {
                    native_options.insert(
                        cadmpeg_ir::codec_name!("f3d:extent_word"),
                        NativeOption::Integer(Dimension::Literal(i64::from(word))),
                    );
                }
                None => source.unstated("the target extent choice"),
            }
        }
    }
    let draft = draft(
        prologue,
        &measures,
        sides,
        origin == Some(ExtrudeOrigin::ProfilePlane),
        &mut native_options,
        source,
    );
    if draft.is_some()
        && !adds(prologue)
        && !(prologue.operation() == DesignExtrudeOperation::Cut
            && !walled(stored.extrude_walls.as_ref(), source)
            && regions_without_holes(&profile))
    {
        losses.push(F3dLossCode::FeatureExtrudeToolTaperAssumed.note(format!(
            "feature {}: the taper is read as the taper of an extrusion that adds material (DR-4240).",
            source.feature
        )));
    }
    if sides == Sides::Second && measures.tapers[0].is_some() {
        losses.push(
            F3dLossCode::FeatureExtrudeZeroSideTaperIgnored.note(format!(
                "Extrude {} ignores the first-side taper because its first side has zero length.",
                source.feature
            )),
        );
    }
    object_members(&profile, source);
    let (kind, left_out) = profile_kind(&profile, source);
    let body = walled_body(
        prologue,
        stored.extrude_walls.as_ref(),
        sides,
        &kind,
        &mut native_options,
        source,
    );
    wall_beside_members(body.as_ref(), &kind, &left_out, source);
    if matches!(sides, Sides::Ahead { .. })
        && (draft.is_some() || matches!(&body, Some(BodyForm::Thin(wall)) if wall.start.is_some()))
    {
        losses.push(F3dLossCode::FeatureExtrudeSameSideShapeAssumed.note(format!(
            "Extrude {} has its two target planes on one side of its start; the taper and the wall of each side are assumed to run from the start to the target of that side (DR-4564).",
            source.feature
        )));
    }
    let targets = targets(prologue.operation(), source);
    Some(FeatureOperation::Extrude(Box::new(Extrude {
        profile,
        loops: None,
        direction: reversed.map(|reversed| ExtrudeDirection::ProfileNormal {
            reversed: Some(Dimension::Literal(reversed)),
        }),
        origin,
        span,
        draft,
        fit: None,
        outside: None,
        sheet_cut: None,
        output: output(prologue.operation(), body, targets),
        native_options,
        source_settings: NativeOptions::new(),
    })))
}

/// Whether the result is a thin wall: the extrusion owns a wall-thickness
/// parameter or stores the thin flag (§3.1).
fn walled(walls: Option<&DesignExtrudeWalls>, source: &Source<'_>) -> bool {
    walls.is_some_and(|walls| walls.thin) || WALLS.iter().any(|role| !source.held(role).is_empty())
}

/// Charge the thin-wall block of a scope that stores an opaque distance word:
/// the assumed place of a thin block, and a block that does not read.
fn walls_behind_opaque_word(
    prologue: DesignExtrudePrologue,
    walls: Option<&DesignExtrudeWalls>,
    source: &Source<'_>,
    losses: &mut Vec<LossNote>,
) {
    let typed = source.scope.has_typed_references();
    if prologue.opaque_distance_word().is_none() || !stores_wall_block(&prologue, typed) {
        return;
    }
    let feature = &source.feature;
    match walls {
        Some(walls) if walls.thin => {
            losses.push(F3dLossCode::FeatureExtrudeOpaqueDistanceWordAssumed.note(format!(
                "Extrude {feature} assumes that its thin-wall block keeps its place behind the opaque distance word (DR-819)."
            )));
        }
        Some(_) => {}
        None => losses.push(F3dLossCode::FeatureExtrudeWallBlockUnparsed.note(format!(
            "Extrude {feature} stores an opaque distance word, and its thin-wall block does not read (DR-819)."
        ))),
    }
}

/// The form of an extrusion's result.
fn walled_body(
    prologue: DesignExtrudePrologue,
    walls: Option<&DesignExtrudeWalls>,
    sides: Sides,
    kind: &ProfileKind,
    native_options: &mut NativeOptions,
    source: &mut Source<'_>,
) -> Option<BodyForm> {
    let solid = prologue.solid_operation();
    if !walled(walls, source) {
        return body_form(Some(solid));
    }
    let wall = walls
        .filter(|walls| solid && walls.thin)
        .and_then(|walls| thin_wall(walls, sides, kind, native_options, source));
    if let Some(wall) = wall {
        return Some(BodyForm::Thin(wall));
    }
    source.unstated("the wall thickness");
    for (role, key) in [
        (WALLS[0], cadmpeg_ir::codec_name!("f3d:Side1WallThickness")),
        (WALLS[1], cadmpeg_ir::codec_name!("f3d:Side2WallThickness")),
    ] {
        if let Some(thickness) = source.role(role, &ValueKind::Quantity(Quantity::LENGTH)) {
            native_options.insert(
                key,
                NativeOption::Length(Dimension::Parameter(thickness.id.clone())),
            );
        }
    }
    (solid && walls.is_none()).then(|| {
        BodyForm::Thin(ThinWall::new(Thickness::Native(
            cadmpeg_core::nonblank_literal!("f3d:wall"),
        )))
    })
}

/// The wall of a thin extrusion: the first stored side's wall over the first
/// side and a symmetric span, and the second stored side's wall over the
/// span's start of a two-sided extrusion. Every held wall parameter is the
/// one its side's slot names.
fn thin_wall(
    walls: &DesignExtrudeWalls,
    sides: Sides,
    kind: &ProfileKind,
    native_options: &mut NativeOptions,
    source: &Source<'_>,
) -> Option<ThinWall> {
    let length = ValueKind::Quantity(Quantity::LENGTH);
    let bound = |index: usize| {
        let parameter = source.owner(walls.sides[index].owner?, &length)?;
        has_role(parameter, WALLS[index]).then_some(parameter)
    };
    for (index, role) in WALLS.iter().enumerate() {
        if source.held(role).is_empty() == walls.sides[index].owner.is_some()
            || (walls.sides[index].owner.is_some() && bound(index).is_none())
        {
            return None;
        }
    }
    let mut wall = |index: usize| {
        let stored = walls.sides[index];
        let value = Dimension::Parameter(bound(index)?.id.clone());
        let side = match (stored.location, kind) {
            (DesignExtrudeWallLocation::Center, _) => return Some(Thickness::Symmetric(value)),
            (DesignExtrudeWallLocation::Side1, ProfileKind::Regions) => WallSide::Inside,
            (DesignExtrudeWallLocation::Side2, ProfileKind::Regions) => WallSide::Outside,
            (DesignExtrudeWallLocation::Side1, ProfileKind::Curves([side, _]))
            | (DesignExtrudeWallLocation::Side2, ProfileKind::Curves([_, side])) => side.clone(),
            (location, ProfileKind::Other) => {
                let (key, name) = if index == 0 {
                    (
                        cadmpeg_ir::codec_name!("f3d:side1_wall_location"),
                        cadmpeg_core::nonblank_literal!("f3d:side1_wall_location"),
                    )
                } else {
                    (
                        cadmpeg_ir::codec_name!("f3d:side2_wall_location"),
                        cadmpeg_core::nonblank_literal!("f3d:side2_wall_location"),
                    )
                };
                let raw = if location == DesignExtrudeWallLocation::Side1 {
                    0
                } else {
                    2
                };
                native_options.insert(key, NativeOption::Integer(Dimension::Literal(raw)));
                WallSide::Native(name)
            }
        };
        Some(Thickness::OneSide {
            value: Some(value),
            side: Some(side),
        })
    };
    let second = walls.sides[1].owner.is_some();
    match sides {
        Sides::One | Sides::Symmetric if !second => Some(ThinWall::new(wall(0)?)),
        Sides::Two if second => Some(ThinWall {
            start: Some(wall(1)?),
            ..ThinWall::new(wall(0)?)
        }),
        Sides::Ahead { last } if second => Some(ThinWall {
            start: Some(wall(1 - last)?),
            ..ThinWall::new(wall(last)?)
        }),
        Sides::One
        | Sides::Symmetric
        | Sides::Two
        | Sides::Second
        | Sides::Same
        | Sides::Ahead { .. } => None,
    }
}

/// What the picks of a profile are.
#[derive(Clone)]
enum ProfileKind {
    /// Sketch regions, which closed loops bound.
    Regions,
    /// Sketch lines and arcs that form one open chain in pick order, and
    /// the sides of the chain that wall locations Side1 and Side2 take.
    Curves([WallSide; 2]),
    /// Picks of another kind or of mixed kinds.
    Other,
}

/// What the picks of `profile` are, and the records of the members that this
/// kind leaves out. Members beside the regions or the curves of a sketch leave
/// the kind of these as it is. A body face is a closed profile, as a region is.
fn profile_kind(profile: &OrderedSelection, source: &Source<'_>) -> (ProfileKind, Vec<u32>) {
    let Picks::Named(picks) = &profile.picks else {
        return (ProfileKind::Other, Vec::new());
    };
    let picks = picks.as_slice();
    let region = |pick: &&Picked| matches!(pick.target, PickTarget::SketchRegion { .. });
    if picks.iter().any(|pick| region(&pick)) {
        let left_out = picks
            .iter()
            .filter(|pick| !region(pick))
            .filter_map(member_record)
            .filter(|record| source.read.face(source.scope, *record).is_none())
            .collect();
        return (ProfileKind::Regions, left_out);
    }
    let sides = |picks: &[&Picked]| {
        let ids: Option<Vec<_>> = picks
            .iter()
            .map(|pick| match &pick.target {
                PickTarget::SketchEntity(id) => Some(id),
                _ => None,
            })
            .collect();
        let curves = source.read.planar_curves(&ids?)?;
        wall_sides(&curves)
    };
    let (others, own): (Vec<_>, Vec<_>) = picks
        .iter()
        .partition(|pick| further_member(pick, source).is_some());
    if let Some(sides) = sides(&own) {
        let left_out = others.into_iter().filter_map(member_record).collect();
        return (ProfileKind::Curves(sides), left_out);
    }
    let kind =
        sides(&picks.iter().collect::<Vec<_>>()).map_or(ProfileKind::Other, ProfileKind::Curves);
    (kind, Vec::new())
}

/// The record that names `pick`.
fn member_record(pick: &Picked) -> Option<u32> {
    let NativeNameValue::Integers(values) = &pick.native.as_ref()?.value else {
        return None;
    };
    let [record] = values.as_slice() else {
        return None;
    };
    u32::try_from(*record).ok()
}

/// The record of `pick` where it is a member of a profile group beside a
/// sketch-profile operand of the extrusion.
fn further_member(pick: &Picked, source: &Source<'_>) -> Option<u32> {
    let operands = sketch_operands(source.scope);
    member_record(pick).filter(|record| !operands.is_empty() && !operands.contains(record))
}

/// Charge the members of `profile` that name a design object beside a
/// sketch-profile operand.
fn object_members(profile: &OrderedSelection, source: &mut Source<'_>) {
    let Picks::Named(picks) = &profile.picks else {
        return;
    };
    let records = picks
        .as_slice()
        .iter()
        .filter(|pick| !matches!(pick.target, PickTarget::Native { .. }))
        .filter_map(|pick| further_member(pick, source))
        .collect::<Vec<_>>();
    if !records.is_empty() {
        source.assume(
            F3dLossCode::FeatureExtrudeProfileMemberAssumed,
            format_args!(
                "the profile group members {records:?} name design objects beside a Sketch-profile operand and are read as sources of the profile (DR-4607)"
            ),
        );
    }
}

/// Charge the side of the wall of `body` where the profile has the members
/// `left_out`, which the side is not read for.
fn wall_beside_members(
    body: Option<&BodyForm>,
    kind: &ProfileKind,
    left_out: &[u32],
    source: &mut Source<'_>,
) {
    let Some(BodyForm::Thin(wall)) = body else {
        return;
    };
    let one_side = |wall: &Thickness| matches!(wall, Thickness::OneSide { .. });
    if left_out.is_empty()
        || !(one_side(&wall.thickness) || wall.start.as_ref().is_some_and(one_side))
    {
        return;
    }
    let read = match kind {
        ProfileKind::Regions => {
            "the inside or the outside of closed profiles, and it is not known that these are closed profiles"
        }
        ProfileKind::Curves(_) => {
            "a side of the chain of Sketch curves, and these are no curves of that chain"
        }
        ProfileKind::Other => return,
    };
    source.assume(
        F3dLossCode::FeatureExtrudeProfileMemberAssumed,
        format_args!(
            "the profile has the further group members {left_out:?}; the wall location is read as {read} (DR-4607)"
        ),
    );
}

/// The profile of an extrusion or a revolution.
pub(super) fn profile(source: &mut Source<'_>) -> OrderedSelection {
    if let Some((profile, shown)) = source.read.shown_profile(source.scope) {
        if let Some(exactness) = shown {
            source.mark("value.profile", exactness);
        }
        return super::selections::profile_anchor(
            profile,
            &source.read.unordered_sketches,
            &source.read.unordered_profile_entities,
        );
    }
    let Some(profile) = source.read.stored_profile(source.scope) else {
        return source.unread("the profile selection");
    };
    let part_of_sketch = |picks: &Picks<Ordered>| {
        matches!(picks, Picks::Named(picks) if picks.as_slice().iter().any(|pick| matches!(
            pick.target,
            PickTarget::Native { within: Some(NativeOwner::Sketch(_)) }
        )))
    };
    if part_of_sketch(&profile.picks) {
        source.unread.push("the regions of the profile selection");
    }
    super::selections::profile_anchor(
        profile,
        &source.read.unordered_sketches,
        &source.read.unordered_profile_entities,
    )
}

/// The bodies that an extrusion or a revolution acts on.
pub(super) fn targets(operation: DesignExtrudeOperation, source: &mut Source<'_>) -> Targets {
    let bodies = |source: &Source<'_>, group: &Group| {
        names_bodies(group.role()) || participant_group(operation, group, source)
    };
    let mut groups = source.read.groups(source.scope).iter();
    let held = groups.any(|group| bodies(source, group));
    source.targets(operation, held, |source| {
    let records = source
        .read
        .groups(source.scope)
        .iter()
        .filter(|group| bodies(source, group))
        .flat_map(|group| group.members().iter().map(|member| member.value))
        .collect::<std::collections::BTreeSet<_>>();
    let unverified = source
        .read
        .groups(source.scope)
        .iter()
        .filter(|group| participant_group(operation, group, source))
        .flat_map(|group| {
            crate::design::feature_project::reverse_normal::unverified_bodies(
                source.scope,
                group,
                source.read.index.design_types,
            )
        })
        .collect::<std::collections::BTreeSet<_>>();
    if !unverified.is_empty() {
        source.assume(
            F3dLossCode::FeatureExtrudeParticipantBodyUnverified,
            format_args!(
                "the participant group members {unverified:?} are read as whole bodies, and the type table registers no record for them"
            ),
        );
    }
        source.records(records, TARGET_BODIES)
    })
}

fn participant_group(
    operation: DesignExtrudeOperation,
    group: &Group,
    source: &Source<'_>,
) -> bool {
    operation == DesignExtrudeOperation::Cut
        && source.scope.extrude_prologue().is_some_and(|prologue| {
            matches!(
                prologue.extent(),
                Some(
                    DesignExtrudeExtent::OneSidedThroughAll
                        | DesignExtrudeExtent::TwoSidedThroughAll
                        | DesignExtrudeExtent::SymmetricThroughAll
                        | DesignExtrudeExtent::TwoSidedDistanceThroughAll
                        | DesignExtrudeExtent::TwoSidedThroughAllToFace
                )
            )
        })
        && LimitGroups::shape(group)
        && !group.members().is_empty()
        && group.members().iter().all(|member| {
            source.read.entity(source.scope, member.value).is_none()
                && source.read.face(source.scope, member.value).is_none()
        })
        && crate::design::feature_project::reverse_normal::foreign_bodies(
            source.scope,
            group,
            source.read.index.design_types,
        )
        .is_empty()
}

pub(super) fn body_form(solid: Option<bool>) -> Option<BodyForm> {
    solid.map(|solid| {
        if solid {
            BodyForm::Solid
        } else {
            BodyForm::Sheet
        }
    })
}

/// The plane that `group` selects as a limit or a start of the travel. A work
/// plane is an assumption where the entity that the selection names does not
/// reference its scope (DR-400).
pub(super) fn travel_plane(
    group: &Group,
    operand: &'static str,
    source: &mut Source<'_>,
) -> Option<Construction<kinds::Plane>> {
    let plane = plane(group, operand, source)?;
    let named = group
        .members()
        .first()
        .and_then(|member| source.read.named_work_plane(source.scope, member.value));
    if let Some(scope) = named.filter(|scope| {
        scope
            .work_plane_frame()
            .is_none_or(|frame| frame.work_plane_entity.is_none())
    }) {
        source.assume(
            F3dLossCode::FeatureRevolvePlaneWorkPlaneAssumed,
            format_args!(
                "{operand} is read from work plane scope {}, the record after the identity of its selection; no constructed plane entity at that identity references the scope (DR-400)",
                scope.record_index
            ),
        );
    }
    Some(plane)
}

/// The plane that `group` selects.
pub(super) fn plane(
    group: &Group,
    operand: &'static str,
    source: &mut Source<'_>,
) -> Option<Construction<kinds::Plane>> {
    let [member] = group.members() else {
        return None;
    };
    let plane = source.read.plane(source.scope, member.value)?;
    Some(Construction::new(
        vec![input(
            source.members(Some(group), operand),
            Some((Subject::Whole, Relation::Coincident)),
        )],
        Some(plane),
    ))
}

fn extent_word(prologue: DesignExtrudePrologue) -> Option<u32> {
    match prologue {
        DesignExtrudePrologue::ReferenceAware {
            direction_face_extend_values,
            ..
        }
        | DesignExtrudePrologue::ShiftedReferenceAware {
            direction_face_extend_values,
            ..
        }
        | DesignExtrudePrologue::LegacyShifted {
            direction_face_extend_values,
            ..
        } => Some(direction_face_extend_values[1]),
        DesignExtrudePrologue::LegacyDistance { .. } => None,
    }
}

/// The symmetric reading named by the explicit measurement word, when the
/// record states one.
fn symmetric_measure(prologue: DesignExtrudePrologue) -> Option<SymmetricMeasure> {
    match prologue.distance_tail()?.measurement {
        DesignExtrudeMeasurement::EachSide => Some(SymmetricMeasure::PerSide),
        DesignExtrudeMeasurement::WholeTravel => Some(SymmetricMeasure::Total),
        DesignExtrudeMeasurement::Sided => None,
    }
}

/// The loss note emitted when a symmetric Extrude has a distance but no stated
/// measurement convention.
fn unstated_measure_message(feature: &cadmpeg_ir::design::ids::FeatureId) -> String {
    format!(
        "Extrude {feature} leaves the symmetric span's measure unstated: the native record stores no symmetric measurement convention."
    )
}

fn extent(
    prologue: DesignExtrudePrologue,
    measures: &Measures,
    faces: &LimitGroups<'_>,
    native_options: &mut NativeOptions,
    source: &mut Source<'_>,
    losses: &mut Vec<LossNote>,
) -> Extent {
    use DesignExtrudeExtent as Form;
    let stored_reversed = prologue.direction_reversed();
    // A signed distance gives the side that the prologue gives to the others.
    let signed = measures.along.as_ref().filter(|_| !measures.unsigned);
    let distance_reversed = match signed {
        Some(_) if stored_reversed => None,
        Some(along) => Some(along.value < 0.0),
        None => Some(stored_reversed),
    };
    let sign = if distance_reversed == Some(true) && signed.is_some() {
        -1.0
    } else {
        1.0
    };
    // The direction of a span without a distance, along the profile normal.
    let along = if stored_reversed { -1.0 } else { 1.0 };
    let mut target = |sense: f64, group, side: usize, source: &mut Source<'_>| {
        let offset = measures.offsets[side].as_ref();
        to_group(group, (side, offset), sense, native_options, source, losses)
    };
    let (reversed, start, end, sides) = match prologue.extent() {
        None => {
            return Extent {
                reversed: Some(stored_reversed),
                span: None,
                sides: Sides::One,
            }
        }
        Some(Form::OneSidedDistance) => (
            distance_reversed,
            Limit::AtOrigin,
            amount(measures.along.as_ref(), sign, source),
            Sides::One,
        ),
        Some(Form::TwoSidedDistance) => two_distances(measures, stored_reversed, source),
        Some(Form::TwoSidedDistanceThroughAll) => (
            distance_reversed,
            Limit::ThroughAll,
            amount(measures.along.as_ref(), sign, source),
            Sides::Two,
        ),
        Some(Form::TwoSidedDistanceToFace | Form::TwoSidedDistanceToFaceControlOne) => (
            distance_reversed,
            target(-sign, faces.end(), 1, source),
            amount(measures.along.as_ref(), sign, source),
            Sides::Two,
        ),
        Some(Form::TwoSidedThroughAllToFace) => (
            Some(stored_reversed),
            target(-along, faces.end(), 1, source),
            Limit::ThroughAll,
            Sides::Two,
        ),
        Some(Form::TwoSidedTargetToDistanceOptionZero) => {
            let distance = measures.along.as_ref().or(measures.against.as_ref());
            let start = match distance {
                Some(distance) if distance.value == 0.0 => Limit::AtOrigin,
                Some(distance) => amount(Some(distance), distance.value.signum(), source),
                None => amount(None, 1.0, source),
            };
            (
                Some(stored_reversed),
                start,
                target(along, faces.end(), 0, source),
                Sides::Two,
            )
        }
        Some(
            Form::TwoSidedToTargetsOptionZero
            | Form::TwoSidedToTargetsOptionTwo
            | Form::TwoSidedToFaces,
        ) => {
            let targets = faces.two_ends();
            let placed = target_side::between(targets, prologue, measures, faces, source);
            let order = placed.map_or(
                target_side::Order {
                    reversed: stored_reversed,
                    last: 0,
                    same: false,
                },
                |(order, _)| order,
            );
            let along = if order.reversed { -1.0 } else { 1.0 };
            let near = 1 - order.last;
            let start = target(-along, targets[near], near, source);
            let end = target(along, targets[order.last], order.last, source);
            let assumed = match placed {
                None => Some("by its stored direction reversal: its start and its two targets are not read as distinct planes parallel to the profile plane"),
                Some((_, true)) => {
                    Some("between its two target planes in the order that their offsets give them")
                }
                Some(_) if stored_reversed && !order.reversed => {
                    Some("between its two target planes, against its stored direction reversal")
                }
                Some(_) => None,
            };
            if let Some(reading) = assumed {
                losses.push(target_direction(source, reading));
            }
            let sides = if order.same {
                Sides::Ahead { last: order.last }
            } else {
                Sides::Two
            };
            (Some(order.reversed), start, end, sides)
        }
        Some(Form::SymmetricDistance) => {
            let amount = measures.along.as_ref().and_then(|along| along.length(sign));
            let measure = symmetric_measure(prologue);
            if amount.is_none() {
                source.unstated("the distance of the extent");
            } else if measure.is_none() {
                losses.push(
                    F3dLossCode::FeatureExtrudeSymmetricMeasureUnstated
                        .note(unstated_measure_message(source.feature)),
                );
            }
            return Extent {
                reversed: distance_reversed,
                span: Some(Span::Symmetric {
                    amount,
                    measure,
                    limit: None,
                }),
                sides: Sides::Symmetric,
            };
        }
        Some(Form::TwoSidedThroughAll) => (
            Some(stored_reversed),
            Limit::ThroughAll,
            Limit::ThroughAll,
            Sides::Two,
        ),
        Some(Form::SymmetricThroughAll) => (
            Some(stored_reversed),
            Limit::ThroughAll,
            Limit::ThroughAll,
            Sides::Symmetric,
        ),
        Some(Form::OneSidedToFace) => {
            let toward = target_side::toward(faces.end(), prologue, measures, faces, source);
            let reversed = toward.as_ref().map_or(stored_reversed, |to| to.reversed);
            let along = if reversed { -1.0 } else { 1.0 };
            let end = target(along, faces.end(), 0, source);
            let assumed = match toward {
                None => Some("by its stored direction reversal: its target is not read as a plane that the whole profile meets on one side of its start plane"),
                Some(to) if to.by_offset => {
                    Some("to its target plane as its offset moves it across the start plane")
                }
                Some(_) => None,
            };
            if let Some(reading) = assumed {
                losses.push(target_direction(source, reading));
            }
            (Some(reversed), Limit::AtOrigin, end, Sides::One)
        }
        Some(Form::OneSidedThroughNext) => (
            Some(stored_reversed),
            Limit::AtOrigin,
            Limit::Native(cadmpeg_core::nonblank_literal!("f3d:through_next")),
            Sides::One,
        ),
        Some(Form::OneSidedThroughAll) => (
            Some(stored_reversed),
            Limit::AtOrigin,
            Limit::ThroughAll,
            Sides::One,
        ),
    };
    if reversed
        .is_some_and(|reversed| !target_side::on_sides(reversed, prologue, measures, faces, source))
    {
        losses.push(target_direction(
            source,
            "as its stored direction reversal or the sign of its distance states: the target of one of its two sides is not read on its own side of the start",
        ));
    }
    Extent {
        reversed,
        span: Some(Span::Between {
            start: Box::new(start),
            end: Box::new(end),
        }),
        sides,
    }
}

fn amount(measure: Option<&Measure>, sign: f64, source: &mut Source<'_>) -> Limit<Length> {
    match measure.and_then(|measure| measure.length(sign)) {
        Some(amount) => Limit::Amount(amount),
        None => {
            source.unread.push("a distance of the extent");
            Limit::Unread
        }
    }
}

/// The span between the two ends that two signed distances place on the profile
/// normal: the first at its distance, and the second at the negative of its
/// distance. The span ends at the end that is farther from the profile plane,
/// and at the first where the profile plane lies between them.
fn two_distances(
    measures: &Measures,
    stored_reversed: bool,
    source: &mut Source<'_>,
) -> (Option<bool>, Limit<Length>, Limit<Length>, Sides) {
    let (along, against) = (measures.along.as_ref(), measures.against.as_ref());
    let (a, b) = (
        along.map_or(0.0, |along| along.value),
        against.map_or(0.0, |against| against.value),
    );
    let sign = |value: f64| if value < 0.0 { -1.0 } else { 1.0 };
    let same = a * b < 0.0;
    let second = (same && a.abs() < b.abs()) || (a == 0.0 && b != 0.0);
    let (sense, start, end) = if second {
        let sense = sign(-b);
        (sense, (along, -sense), (against, -sense))
    } else {
        let sense = sign(a);
        (sense, (against, sense), (along, sense))
    };
    (
        (!stored_reversed).then_some(sense < 0.0),
        amount(start.0, start.1, source),
        amount(end.0, end.1, source),
        match (same, second) {
            (true, _) => Sides::Same,
            (false, true) => Sides::Second,
            (false, false) => Sides::Two,
        },
    )
}

/// A limit at what `group` selects. The stored offset runs along the outward
/// normal of a plane face, and the offset of a limit runs along `sense` times
/// the profile normal.
fn to_group(
    group: Option<&Group>,
    (side, offset): (usize, Option<&Measure>),
    sense: f64,
    native_options: &mut NativeOptions,
    source: &mut Source<'_>,
    losses: &mut Vec<LossNote>,
) -> Limit<Length> {
    const TARGET: &str = "the target of the extent";
    let Some(group) = group else {
        source.unread.push(TARGET);
        return Limit::Unread;
    };
    let offset = offset.filter(|offset| offset.value != 0.0);
    if let Some(plane) = travel_plane(group, TARGET, source) {
        return Limit::ToPlane(match offset {
            Some(offset) => offset_plane(plane, side, offset, native_options, source, losses),
            None => plane,
        });
    }
    let target = source.members(Some(group), TARGET);
    let offset = offset.and_then(|offset| {
        // The offset of an inclined target has two readings (DR-461).
        let turn = facing(group, source)
            .filter(|cosine| 1.0 - cosine.abs() <= EPS_PARALLEL)
            .map(|cosine| (cosine * sense).signum());
        match turn.and_then(|turn| offset.length(turn)) {
            Some(distance) => {
                losses.push(F3dLossCode::FeatureExtrudeTargetOffsetAssumed.note(format!(
                    "feature {}: the offset of a target of the extent is read along the outward normal of the target face (DR-461).",
                    source.feature
                )));
                Some(LimitOffset::Distance(distance))
            }
            None => {
                keep_offset(side, offset, native_options, source);
                None
            }
        }
    });
    Limit::ToGeometry {
        target,
        offset,
        extend: None,
        far: None,
    }
}

/// The target `plane` moved by the stored `offset` along the normal of the
/// plane. The reading is an assumption where the plane does not face along the
/// profile normal (DR-461).
fn offset_plane(
    mut plane: Construction<kinds::Plane>,
    side: usize,
    offset: &Measure,
    native_options: &mut NativeOptions,
    source: &mut Source<'_>,
    losses: &mut Vec<LossNote>,
) -> Construction<kinds::Plane> {
    let moved = plane.resolved.as_ref().and_then(|value| {
        let along = Vector3::from(value.normal);
        let origin = FinitePoint3::new(value.origin.get().translated(along, offset.value))?;
        let moved = PlaneValue {
            origin,
            ..value.clone()
        };
        Some((moved, along))
    });
    match (moved, offset.length(1.0), plane.inputs.as_mut_slice()) {
        (Some((moved, along)), Some(distance), [input]) => {
            input.role = Some(InputRole {
                subject: Subject::Whole,
                relation: Relation::Offset,
            });
            input.value = Some(ScalarDimension::Length(distance));
            plane.resolved = Some(moved);
            let profile: Option<Vector3> = source.read.profile_normal(source.scope);
            if profile.is_none_or(|normal| 1.0 - along.dot(normal) > EPS_PARALLEL) {
                losses.push(F3dLossCode::FeatureExtrudeTargetOffsetAssumed.note(format!(
                    "feature {}: the offset of a target of the extent is read along the normal of the target plane (DR-461).",
                    source.feature
                )));
            }
        }
        _ => keep_offset(side, offset, native_options, source),
    }
    plane
}

/// Keep the target offset of `side` as a native option.
fn keep_offset(
    side: usize,
    offset: &Measure,
    native_options: &mut NativeOptions,
    source: &mut Source<'_>,
) {
    let key = [
        cadmpeg_ir::codec_name!("f3d:Side1Offset"),
        cadmpeg_ir::codec_name!("f3d:Side2Offset"),
    ][side]
        .clone();
    if let Some(distance) = offset.length(1.0) {
        native_options.insert(key, NativeOption::Length(distance));
    }
    source.unread.push("the side of a target offset");
}

/// The cosine between the outward normal of the plane face that `group` selects
/// and the profile normal, where they are not perpendicular.
fn facing(group: &Group, source: &Source<'_>) -> Option<f64> {
    const EPS_FACING: f64 = 1e-9;
    let outward = source.read.outward(source.scope, group)?.unit()?;
    let normal: Vector3 = source.read.profile_normal(source.scope)?;
    Some(outward.dot(normal)).filter(|cosine| cosine.abs() > EPS_FACING)
}

/// The assumed `reading` of the direction of an extrusion to a target.
fn target_direction(source: &Source<'_>, reading: &str) -> LossNote {
    F3dLossCode::FeatureExtrudeTargetDirectionAssumed.note(format!(
        "Extrude {} travels {reading} (DR-461).",
        source.feature
    ))
}

/// Whether an extrusion with a selected-face start holds no start group, and
/// so starts at the offset profile plane (DR-322).
fn absent_start_group(prologue: DesignExtrudePrologue, faces: &LimitGroups<'_>) -> bool {
    faces.start.is_empty()
        && matches!(faces.ends[..], [end] if end.extrude_face_role().is_some())
        && prologue.extent() == Some(DesignExtrudeExtent::OneSidedToFace)
}

/// The start, with `sign` the sign of the direction along the profile normal.
fn origin(
    prologue: DesignExtrudePrologue,
    measures: &Measures,
    faces: &LimitGroups<'_>,
    sign: f64,
    source: &mut Source<'_>,
    losses: &mut Vec<LossNote>,
) -> Option<ExtrudeOrigin> {
    const START: &str = "the start faces";
    let stored = measures.profile_offset.as_ref();
    let offset = match prologue.start() {
        DesignExtrudeStart::ProfilePlane => return Some(ExtrudeOrigin::ProfilePlane),
        DesignExtrudeStart::OffsetProfilePlane => true,
        DesignExtrudeStart::FromFace => absent_start_group(prologue, faces),
    };
    if offset {
        let offset = stored.and_then(|offset| offset.length(sign));
        if offset.is_none() {
            source.unstated("the start offset");
        }
        if prologue.start() == DesignExtrudeStart::FromFace {
            losses.push(F3dLossCode::FeatureExtrudeStartFaceAbsentAssumed.note(format!(
                "Extrude {} reads its selected-face start without a start group as the offset profile plane (DR-322).",
                source.feature
            )));
        }
        return offset.map(ExtrudeOrigin::Offset);
    }
    let stored = stored.filter(|offset| offset.value != 0.0);
    let cosine = match faces.start[..] {
        [group] => facing(group, source).or_else(|| target_side::facing(group, prologue, source)),
        _ => None,
    };
    if stored.is_some() && cosine.is_none_or(|cosine| 1.0 - cosine.abs() > EPS_PARALLEL) {
        losses.push(F3dLossCode::FeatureExtrudeStartOffsetDirectionAssumed.note(format!(
            "Extrude {} assumes the direction of its start offset; the specification settles it only for a start plane or a planar start face whose normal the decoder resolves parallel or antiparallel to the travel. An inclined one reads the stored distance divided by the normal-travel cosine, and any other start keeps the stored distance along the travel (DR-1085).",
            source.feature
        )));
    }
    let [group] = faces.start[..] else {
        return Some(ExtrudeOrigin::Faces {
            faces: source.unread(START),
            offset: stored.and_then(|offset| offset.length(1.0)),
        });
    };
    if stored.is_none() {
        if let Some(plane) = travel_plane(group, START, source) {
            return Some(ExtrudeOrigin::Plane(plane));
        }
    }
    // The stored offset runs along the outward normal of the start face, or
    // along the normal of the start plane.
    let offset = stored.and_then(|offset| match cosine {
        Some(cosine) if 1.0 - cosine.abs() > EPS_PARALLEL => {
            Length::new(offset.value / (cosine * sign)).map(Dimension::Literal)
        }
        cosine => offset.length(cosine.map_or(1.0, |cosine| (cosine * sign).signum())),
    });
    Some(ExtrudeOrigin::Faces {
        faces: source.members(Some(group), START),
        offset,
    })
}

/// Keep the nonzero control fields of the sides as native options and charge
/// the readings that the specification leaves open.
fn side_controls(
    controls: DesignExtrudeSideControls,
    prologue: DesignExtrudePrologue,
    source: &Source<'_>,
    native_options: &mut NativeOptions,
    losses: &mut Vec<LossNote>,
) {
    use crate::design::decode::scopes::extrude::side_controls::{
        settled_side_controls, SideSpelling,
    };

    let feature = &source.feature;
    let spelling = SideSpelling::of(prologue, source.scope.has_typed_references());
    let settled = settled_side_controls(controls, prologue, spelling);
    let mut assumed = Vec::new();
    for ((key, name, value), settled) in [
        (
            cadmpeg_ir::codec_name!("f3d:first_side_control"),
            "first-side control word",
            controls.first,
        ),
        (
            cadmpeg_ir::codec_name!("f3d:second_side_control_prefix"),
            "second-side control prefix",
            u32::from(controls.second_prefix),
        ),
        (
            cadmpeg_ir::codec_name!("f3d:second_side_control"),
            "second-side control word",
            controls.second,
        ),
    ]
    .into_iter()
    .zip(settled)
    {
        if value != 0 {
            native_options.insert(
                key,
                NativeOption::Integer(Dimension::Literal(i64::from(value))),
            );
        }
        if !settled {
            assumed.push(format!("{name} {value}"));
        }
    }
    if !assumed.is_empty() {
        losses.push(F3dLossCode::FeatureExtrudeSideControlAssumed.note(format!(
            "Extrude {feature} assumes that {} does not change the stored extent of its side for these side extents in the {} spelling (DR-4208).",
            assumed.join(", "),
            spelling.name()
        )));
    }
    let mut unread = Vec::new();
    for (key, name, value) in [
        (
            cadmpeg_ir::codec_name!("f3d:first_side_target_option"),
            "target option",
            controls.target_option,
        ),
        (
            cadmpeg_ir::codec_name!("f3d:second_side_extent_word"),
            "second-side extent word",
            controls.second_extent_word,
        ),
    ] {
        if let Some(value) = value {
            native_options.insert(
                key,
                NativeOption::Integer(Dimension::Literal(i64::from(value.get()))),
            );
            unread.push(format!("{name} {value}"));
        }
    }
    if !unread.is_empty() {
        losses.push(F3dLossCode::FeatureExtrudeSideControlAssumed.note(format!(
            "Extrude {feature} assumes that {} does not change the stored extent in the {} spelling (DR-4683).",
            unread.join(", "),
            spelling.name()
        )));
    }
    if let Some(target) = controls.shape_target {
        losses.push(F3dLossCode::FeatureExtrudeShapeTargetOrdinalAssumed.note(format!(
            "Extrude {feature} reads the value {} at offset {} as a through-all extent; the bytes also spell a shape target at that scope-reference ordinal (DR-4208A).",
            target.scope_reference_ordinal, target.scope_reference_ordinal_offset
        )));
    }
}

/// Charge each reading that the records of the extrusion do not settle.
fn assumptions(prologue: DesignExtrudePrologue, source: &Source<'_>, losses: &mut Vec<LossNote>) {
    use DesignExtrudeExtent as Form;
    let feature = &source.feature;
    if crate::design::decode::scopes::extrude::assumes_tapered_through_all(prologue) {
        losses.push(F3dLossCode::FeatureExtrudeThroughAllControlsAssumed.note(format!(
            "Extrude {feature} assumes target option 1 preserves both through-all terminations and the independent side taper angles, including the control-word-2 spelling (DR-1197)."
        )));
    }

    if let Some(edges) = source.read.swept_edges(source.scope) {
        losses.push(
            F3dLossCode::FeatureExtrudeSurfaceProfileAssumed.note(format!(
                "Extrude {feature} takes native group {} as its surface profile (DR-328).",
                edges.id
            )),
        );
    }
    if matches!(
        prologue.extent(),
        Some(
            Form::OneSidedDistance
                | Form::TwoSidedDistance
                | Form::SymmetricDistance
                | Form::OneSidedThroughAll
                | Form::TwoSidedThroughAll
                | Form::SymmetricThroughAll
                | Form::TwoSidedDistanceThroughAll
                | Form::TwoSidedThroughAllToFace
        )
    ) && source.read.groups(source.scope).iter().any(|group| {
        LimitGroups::shape(group) && !participant_group(prologue.operation(), group, source)
    }) {
        losses.push(
            F3dLossCode::FeatureExtrudeAuxiliarySelectionNative.note(format!(
                "Extrude {feature} retains an auxiliary selection in its native scope (DR-328)."
            )),
        );
    }
    match prologue.extent() {
        Some(
            Form::TwoSidedTargetToDistanceOptionZero
            | Form::TwoSidedToTargetsOptionZero
            | Form::TwoSidedToTargetsOptionTwo,
        ) => losses.push(F3dLossCode::FeatureExtrudeTargetOptionAssumed.note(format!(
            "Extrude {feature} assumes the target option preserves the selected side terminations (DR-117)."
        ))),
        Some(Form::TwoSidedDistanceToFaceControlOne) => {
            losses.push(F3dLossCode::FeatureExtrudeFaceControlAssumed.note(format!(
                "Extrude {feature} assumes the second-side control preserves the face termination (DR-329)."
            )));
        }
        _ => {}
    }
    if let Some(word) = prologue.opaque_distance_word() {
        losses.push(F3dLossCode::FeatureExtrudeOpaqueDistanceWordAssumed.note(format!(
            "Extrude {feature} reads the stored blind distance with an unspecified word at offset {} (DR-819).",
            word.byte_offset
        )));
    }
}

/// Charge each stored number and group that no limit and no start reads.
fn unused(
    prologue: DesignExtrudePrologue,
    measures: &Measures,
    faces: &LimitGroups<'_>,
    source: &mut Source<'_>,
) {
    use DesignExtrudeExtent as Form;
    let Some(extent) = prologue.extent() else {
        return;
    };
    let start = prologue.start();
    let along = matches!(
        extent,
        Form::OneSidedDistance
            | Form::TwoSidedDistance
            | Form::TwoSidedDistanceThroughAll
            | Form::TwoSidedDistanceToFace
            | Form::TwoSidedDistanceToFaceControlOne
            | Form::TwoSidedTargetToDistanceOptionZero
            | Form::SymmetricDistance
    );
    let against = match extent {
        Form::TwoSidedDistance => true,
        Form::TwoSidedTargetToDistanceOptionZero => measures.along.is_none(),
        _ => false,
    };
    let both = matches!(
        extent,
        Form::TwoSidedToTargetsOptionZero
            | Form::TwoSidedToTargetsOptionTwo
            | Form::TwoSidedToFaces
    );
    let targets = [
        both || matches!(
            extent,
            Form::TwoSidedTargetToDistanceOptionZero | Form::OneSidedToFace
        ),
        both || matches!(
            extent,
            Form::TwoSidedDistanceToFace
                | Form::TwoSidedDistanceToFaceControlOne
                | Form::TwoSidedThroughAllToFace
        ),
    ];
    let nonzero =
        |measure: &Option<Measure>| measure.as_ref().is_some_and(|measure| measure.value != 0.0);
    let [first, second] = &measures.offsets;
    let groups = source.read.groups(source.scope);
    let ended = groups.iter().any(|group| {
        group.extrude_face_role() == Some(DesignExtrudeFaceRole::Termination)
            && faces.ends.is_empty()
    });
    let body = matches!(
        extent,
        Form::TwoSidedDistanceToFace
            | Form::TwoSidedDistanceToFaceControlOne
            | Form::TwoSidedToFaces
    ) && groups.iter().any(|group| LimitGroups::shape(group));
    let unknown = source.own_parameters().any(|parameter| {
        !ROLES
            .iter()
            .chain(&WALLS)
            .any(|role| has_role(parameter, role))
    });
    for (held, operand) in [
        (!along && nonzero(&measures.along), "AlongDistance"),
        (!against && measures.against.is_some(), "AgainstDistance"),
        (
            start == DesignExtrudeStart::ProfilePlane && nonzero(&measures.profile_offset),
            "ProfileOffset",
        ),
        (
            start != DesignExtrudeStart::FromFace && !faces.start.is_empty(),
            "the start faces",
        ),
        (!targets[0] && nonzero(first), "Side1Offset"),
        (!targets[1] && nonzero(second), "Side2Offset"),
        (ended, "the end faces"),
        (body, "the bodies of the extent"),
        (unknown, "a parameter of another role"),
    ] {
        if held {
            source.unstated(operand);
        }
    }
}

/// Whether the extrusion adds material.
fn adds(prologue: DesignExtrudePrologue) -> bool {
    matches!(
        prologue.operation(),
        DesignExtrudeOperation::NewBody | DesignExtrudeOperation::Join
    )
}

/// Whether every pick of `profile` is a sketch region that one loop bounds.
fn regions_without_holes(profile: &OrderedSelection) -> bool {
    let Picks::Named(picks) = &profile.picks else {
        return false;
    };
    picks.as_slice().iter().all(|pick| match &pick.target {
        PickTarget::SketchRegion { region, .. } => region.holes.is_empty(),
        PickTarget::SketchLoopRegion { holes, .. } => holes.is_empty(),
        _ => false,
    })
}

/// The taper of an extrusion from its profile plane. A positive angle widens
/// the outer loop away from the plane. The tapers of an extrusion from another
/// plane are options.
fn draft(
    prologue: DesignExtrudePrologue,
    measures: &Measures,
    sides: Sides,
    from_profile: bool,
    native_options: &mut NativeOptions,
    source: &mut Source<'_>,
) -> Option<ExtrudeDraft> {
    let [first, second] = measures.tapers.each_ref().map(Option::as_ref);
    first.or(second)?;
    let ends = match sides {
        Sides::One if second.is_none() => Some([first, None]),
        Sides::Symmetric if second.is_none() => Some(match prologue.extent() {
            Some(DesignExtrudeExtent::SymmetricThroughAll) => [first, first],
            _ => [first, None],
        }),
        Sides::Two | Sides::Ahead { last: 0 } => Some([first, second]),
        Sides::Second => Some([second, None]),
        Sides::Ahead { .. } => Some([second, first]),
        Sides::One | Sides::Symmetric | Sides::Same => None,
    };
    if ends.is_none() {
        source.unstated("the taper");
    }
    if let Some([end, start]) = ends.filter(|_| from_profile) {
        let angle = |taper: Option<&Measure>| taper.and_then(|taper| taper.angle(-1.0));
        return Some(ExtrudeDraft {
            end: angle(end),
            start: angle(start),
            neutral: Some(DraftNeutral::Origin),
            holes: Some(HoleDraft::WithRegion),
        })
        .filter(|draft| draft.end.is_some() || draft.start.is_some());
    }
    for (taper, key) in [
        (first, cadmpeg_ir::codec_name!("f3d:TaperAngle")),
        (second, cadmpeg_ir::codec_name!("f3d:Side2TaperAngle")),
    ] {
        if let Some(angle) = taper.and_then(|taper| taper.angle(1.0)) {
            native_options.insert(key, NativeOption::Angle(angle));
        }
    }
    None
}

/// Resolves unstated symmetric `Extrude` span measures from stored input and
/// after evaluations, marking derived measures and clearing their unstated
/// loss notes.
pub(super) fn resolve_symmetric_measures(
    ir: &mut cadmpeg_ir::CadIr,
    records: &super::records::Records,
    projected_scope: Option<&cadmpeg_ir::ids::ProductDefinitionId>,
    marks: &mut Vec<super::exactness::Mark>,
    losses: &mut Vec<LossNote>,
) {
    use std::collections::{HashMap, HashSet};

    use cadmpeg_core::decode::ResourceLimits;
    use cadmpeg_ir::design::container::Container;
    use cadmpeg_ir::design::edit::SymmetricStartPolicy;
    use cadmpeg_ir::design::feature::FeatureOperation;
    use cadmpeg_ir::design::ops::shared::Span;
    use cadmpeg_ir::design::refs::Member;
    use cadmpeg_ir::index::FastBuildHasher;
    use cadmpeg_ir::Exactness;

    let limits = ResourceLimits::desktop();
    let empty_start_features: std::collections::BTreeSet<_> = records
        .design_parameter_scopes
        .iter()
        .filter(|scope| scope.enters_empty_state())
        .map(crate::record_ids::neutral_feature_id)
        .collect();

    let mut container_by_id: HashMap<&str, &Container, FastBuildHasher> =
        HashMap::with_capacity_and_hasher(ir.design.containers.len(), FastBuildHasher::default());
    for container in &ir.design.containers {
        container_by_id
            .entry(container.id().as_str())
            .or_insert(container);
    }

    let mut feature_scope_map: HashMap<
        &str,
        &cadmpeg_ir::design::scope::DesignScope,
        FastBuildHasher,
    > = HashMap::default();
    for scope in &ir.design.scopes {
        for container_id in &scope.roots {
            if let Some(Container::Ordered { members, .. }) =
                container_by_id.get(container_id.as_str()).copied()
            {
                for member in members {
                    if let Member::Feature(fid) = member {
                        feature_scope_map.entry(fid.as_str()).or_insert(scope);
                    }
                }
            }
        }
    }

    let mut candidates = Vec::new();
    let mut requests = Vec::new();
    for (feature_idx, feature) in ir.design.features.iter().enumerate() {
        let FeatureOperation::Extrude(extrude) = &feature.definition.operation else {
            continue;
        };
        let Some(Span::Symmetric {
            amount: Some(_),
            measure: None,
            limit: None,
        }) = &extrude.span
        else {
            continue;
        };
        let feature_scope = feature_scope_map.get(feature.id.as_str()).copied();
        let in_projected_root = match (projected_scope, feature_scope) {
            (Some(root), Some(scope)) => &scope.definition == root,
            _ => false,
        };
        let scope_cfg = feature_scope.and_then(|scope| scope.active_configuration.as_ref());
        let start_policy = if in_projected_root && empty_start_features.contains(&feature.id) {
            SymmetricStartPolicy::VerifiedEmptyStart
        } else {
            SymmetricStartPolicy::RequireStoredState
        };
        candidates.push((feature_idx, feature.id.clone()));
        requests.push((&feature.id, scope_cfg, start_policy));
    }

    if requests.is_empty() {
        return;
    }

    let resolved = ir.resolve_symmetric_extrude_measures_with_policy(&requests, &limits);
    let mut updates = Vec::new();
    for ((feature_idx, fid), measured) in candidates.into_iter().zip(resolved) {
        if let Some(measured) = measured {
            updates.push((feature_idx, fid, measured));
        }
    }

    if updates.is_empty() {
        return;
    }

    let unstated_code = F3dLossCode::FeatureExtrudeSymmetricMeasureUnstated.kind();
    let cleared: HashSet<String, FastBuildHasher> = updates
        .iter()
        .map(|(_, fid, _)| unstated_measure_message(fid))
        .collect();
    losses.retain(|loss| !(loss.code == unstated_code && cleared.contains(&loss.message)));

    for (feature_idx, fid, measured) in updates {
        if let Some(feature) = ir.design.features.get_mut(feature_idx) {
            if let FeatureOperation::Extrude(extrude) = &mut feature.definition.operation {
                if let Some(Span::Symmetric { measure, .. }) = &mut extrude.span {
                    *measure = Some(measured);
                    marks.push(super::exactness::Mark {
                        owner: super::exactness::MarkOwner::Feature(fid),
                        field: "value.span.measure".to_owned(),
                        exactness: Exactness::Derived,
                    });
                }
            }
        }
    }
}

#[cfg(test)]
pub(super) mod tests;
