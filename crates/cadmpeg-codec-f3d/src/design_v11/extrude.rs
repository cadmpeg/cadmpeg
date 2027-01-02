// SPDX-License-Identifier: Apache-2.0
//! Extrusions in the v11 design layer (§6.3).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

pub(super) mod absent_limit;
mod at_target;
pub(super) mod cap_sketch;
pub(super) mod chain;
mod face_extend;
mod limit_point;
mod opposed_normal;
mod other_component;
mod outside_target;
pub(super) mod profile_place;
mod shown_end;
mod target_side;

use cadmpeg_ir::design::construction::{
    kinds, Construction, ConstructionInput, InputRole, PlaneValue, Relation, ScalarDimension,
    Subject,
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
    BodyForm, LimitOffset, NativeOption, NativeOptions, Targets, Thickness, ThinWall, WallSide,
};
use cadmpeg_ir::design::parameter::ParameterValue;
#[cfg(test)]
use cadmpeg_ir::design::selection::NativeOwner;
use cadmpeg_ir::design::selection::{OrderedSelection, PickTarget, Picked, Picks};
use cadmpeg_ir::design::units::{Quantity, ValueKind};
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::report::loss::{withdraw_all, LossNote};
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::scalar::{Angle, Length};
use cadmpeg_ir::transform::Transform;

use super::body::{names_bodies, output, Source, TARGET_BODIES};
use super::pattern::has_role;
use super::read::{sketch_operands, ProfileFrame, Read};
use crate::design::decode::body_consumers::EXTRUDE_TYPE_GUID;
use crate::design::decode::meta::scope_record_version;
use crate::design::decode::scopes::extrude::walls::stores_wall_block;
use crate::design::extrude_travel::{
    Held, LimitGroups, Numbers, Sides, Stored, StoredEnd, StoredExtent, StoredSides,
};
use crate::loss::F3dLossCode;
use cadmpeg_f3d_native::records::feature::extrude::{
    DesignExtrudeExtent, DesignExtrudeOpaqueDistanceWord, DesignExtrudeOperation,
    DesignExtrudePrologue, DesignExtrudeSideControls, DesignExtrudeStart,
    DesignExtrudeWallLocation, DesignExtrudeWalls,
};
use cadmpeg_f3d_native::records::feature::scope::DesignExtrudeScope;
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup;
use cadmpeg_f3d_native::records::topology::extrude_selection::DesignExtrudeFaceRole;
use chain::wall_sides;

type Group = DesignConstructionOperandGroup;
type Measure = Stored<ParameterId>;
type Measures = Numbers<ParameterId>;

impl Measure {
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

fn measures(stored: &DesignExtrudeScope, source: &mut Source<'_>) -> Measures {
    let lanes = stored.fixed_extrude_parameters.as_ref();
    let measures = Measures::read(lanes, |role, quantity| {
        let held = source.held(role);
        let parameter = match held.as_slice() {
            [] => return Held::Absent,
            [parameter] if parameter.kind == Some(ValueKind::Quantity(quantity)) => *parameter,
            _ => return Held::Unread,
        };
        match &parameter.value {
            Some(ParameterValue::Number(value)) => Held::Number(value.get(), parameter.id.clone()),
            _ => Held::Unread,
        }
    });
    for role in &measures.unread {
        source.unstated(*role);
    }
    measures
}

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

struct Extent {
    reversed: Option<bool>,
    span: Option<Span<Length>>,
    sides: Sides,
    last: usize,
    at_body: [bool; 2],
}

pub(super) fn extrude(
    stored: &DesignExtrudeScope,
    source: &mut Source<'_>,
    losses: &mut Vec<LossNote>,
) -> Option<FeatureOperation> {
    let prologue = stored.extrude_prologue?;
    let measures = measures(stored, source);
    let groups = source.read.groups(source.scope).iter().copied();
    let faces = LimitGroups::read(source.scope, prologue, groups);
    let mut native_options = NativeOptions::new();
    if crate::design::decode::scopes::extrude::is_tapered_through_all(prologue) {
        native_options.insert(
            cadmpeg_ir::codec_name!("f3d:through_all_target_option"),
            NativeOption::Integer(Dimension::Literal(1)),
        );
    }
    let mut profile = profile(source);
    let mut sketch_placement = None;
    if !profile_place::state_faces(&mut profile, &mut native_options, source) {
        sketch_placement = profile_place::state(&mut profile, &mut native_options, source);
        profile_place::charge_unplaced_faces(source, losses);
    }
    let Extent {
        reversed,
        mut span,
        sides,
        last,
        at_body,
    } = extent(
        prologue,
        &measures,
        &faces,
        &mut native_options,
        source,
        losses,
    );
    let reversed = opposed_normal::direction(
        stored,
        reversed,
        starts_at_an_offset(prologue, &measures, &faces),
        source,
        losses,
    );
    if reversed.is_none() {
        source.unstated("the direction");
    }
    if span.is_none() {
        source.unstated("the extent");
    }
    let origin = origin(
        prologue,
        &measures,
        &faces,
        reversed,
        &mut native_options,
        source,
        losses,
    );
    assumptions(prologue, stored.extrude_side_controls, source, losses);
    if faces.second_alone.is_some() {
        losses.push(F3dLossCode::FeatureExtrudeFirstTargetAbsentAssumed.note(format!(
            "Extrude {} ends its first side at a target and names no target group for it; the first side is assumed to have no travel, and the Extrude runs from its start to the target of the second side (DR-360).",
            source.feature
        )).with_entity(source.feature.as_str()));
    }
    walls_behind_opaque_word(prologue, stored.extrude_walls.as_ref(), source, losses);
    if let Some(controls) = stored.extrude_side_controls {
        side_controls(controls, prologue, source, &mut native_options, losses);
        if (controls.second_prefix, controls.second) != (0, 0)
            && stored.extrude_walls.is_some_and(|walls| walls.thin)
        {
            losses.push(F3dLossCode::FeatureExtrudeSideControlAssumed.note(format!(
                "Extrude {} assumes that its thin-wall block keeps its place behind the nonzero control fields of the second side (DR-4208).",
                source.feature
            )).with_entity(source.feature.as_str()));
        }
    }
    unused(prologue, &measures, &faces, source);
    at_target::state(stored, last, at_body, &mut span, &faces, source, losses);
    if let Some(span) = &mut span {
        let at_point = |group: &&Group| limit_point::read(group, source).is_some();
        if ends_at_geometry(span) || faces.ends.iter().any(at_point) {
            match extent_word(prologue) {
                Some(word)
                    if face_extend::state(prologue, word, faces.end(), span, source, losses) => {}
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
        span.as_ref(),
        &measures,
        sides,
        origin == Some(ExtrudeOrigin::ProfilePlane)
            || sides == Sides::One && starts_parallel(origin.as_ref(), prologue, &faces, source),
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
        )).with_entity(source.feature.as_str()));
    }
    if prologue.against_reference_offset().is_some() && matches!(measures.tapers, [Some(_), None]) {
        losses.push(F3dLossCode::FeatureExtrudeSecondSideTaperAssumed.note(format!(
            "Extrude {} stores one taper for two sides; the taper is assumed to apply to the first side alone (DR-6414).",
            source.feature
        )).with_entity(source.feature.as_str()));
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
        )).with_entity(source.feature.as_str()));
    }
    let targets = targets(prologue.operation(), source);
    let direction =
        reversed.map(|reversed| travel(&profile, reversed, sketch_placement, source.read));
    Some(FeatureOperation::Extrude(Box::new(Extrude {
        direction,
        origin,
        span,
        draft,
        native_options,
        ..Extrude::new(profile, output(prologue.operation(), body, targets))
    })))
}

/// The direction of travel in the component of the Extrude. `placement` takes
/// the Sketch of the profile into that component.
fn travel(
    profile: &OrderedSelection,
    reversed: bool,
    placement: Option<Transform>,
    read: &Read<'_>,
) -> ExtrudeDirection {
    let normal = match &profile.picks {
        Picks::Named(picks) => read.spatial_curves_normal(picks.as_slice()),
        _ => None,
    };
    let normal = match placement {
        Some(placement) => {
            normal.and_then(|normal| profile_place::placed_direction(normal, placement))
        }
        None => normal,
    };
    match normal {
        Some(normal) => ExtrudeDirection::Along {
            direction: Box::new(Construction::<kinds::Direction>::new(
                Vec::new(),
                Some(if reversed { normal.negated() } else { normal }),
            )),
            lengths_along_normal: None,
        },
        None => ExtrudeDirection::ProfileNormal {
            reversed: Some(Dimension::Literal(reversed)),
        },
    }
}

/// Whether the result is a thin wall: the extrusion owns a wall-thickness
/// parameter or stores the thin flag (§3.1).
fn walled(walls: Option<&DesignExtrudeWalls>, source: &Source<'_>) -> bool {
    walls.is_some_and(|walls| walls.thin) || WALLS.iter().any(|role| !source.held(role).is_empty())
}

fn open_distance_word(prologue: DesignExtrudePrologue) -> Option<DesignExtrudeOpaqueDistanceWord> {
    prologue
        .opaque_distance_word()
        .filter(|_| prologue.extent() != Some(DesignExtrudeExtent::SymmetricDistance))
}

fn walls_behind_opaque_word(
    prologue: DesignExtrudePrologue,
    walls: Option<&DesignExtrudeWalls>,
    source: &Source<'_>,
    losses: &mut Vec<LossNote>,
) {
    let scope = source.scope;
    let typed = scope.has_typed_references();
    let types = source.read.index.design_types;
    let version = scope_record_version(types, scope, scope.record_index, EXTRUDE_TYPE_GUID);
    if prologue.opaque_distance_word().is_none() || !stores_wall_block(&prologue, typed, version) {
        return;
    }
    let feature = &source.feature;
    match walls {
        Some(walls) if walls.thin && open_distance_word(prologue).is_some() => {
            losses.push(F3dLossCode::FeatureExtrudeOpaqueDistanceWordAssumed.note(format!(
                "Extrude {feature} assumes that its thin-wall block keeps its place behind the opaque distance word (DR-819)."
            )).with_entity(feature.as_str()));
        }
        Some(_) => {}
        None => losses.push(F3dLossCode::FeatureExtrudeWallBlockUnparsed.note(format!(
            "Extrude {feature} stores an opaque distance word, and its thin-wall block does not read (DR-819)."
        ))),
    }
}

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
            start: Some(wall(1_usize.checked_sub(last)?)?),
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

#[derive(Clone)]
enum ProfileKind {
    Regions,
    Curves([WallSide; 2]),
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
        wall_sides(&curves, source.read.tolerances.linear.get())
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

pub(super) fn profile(source: &mut Source<'_>) -> OrderedSelection {
    if let Some(profile) = cap_sketch::profile(source.scope) {
        source.mark("value.profile", cadmpeg_ir::Exactness::Inferred);
        return profile;
    }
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
    if super::sheet_metal::selection_has_sketch_native_pick(&profile) {
        source.unread.push("the regions of the profile selection");
    }
    let whole = matches!(&profile.picks, Picks::Named(picks) if picks.as_slice().iter().any(|pick| {
        matches!(pick.target, PickTarget::Sketch(_))
    }));
    if whole && source.read.selects_part_of_sketch(source.scope) {
        source.assume(
            F3dLossCode::FeatureProfileWholeSketchAssumed,
            "its profile is assumed to be the whole Sketch, because no region is read from its stored selection (DR-780)",
        );
    }
    super::selections::profile_anchor(
        profile,
        &source.read.unordered_sketches,
        &source.read.unordered_profile_entities,
    )
}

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
                        | DesignExtrudeExtent::TwoSidedThroughAllDistance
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
pub(super) fn charge_unconfirmed_work_plane(
    group: &Group,
    operand: &'static str,
    source: &mut Source<'_>,
) {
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
}

pub(super) fn travel_plane(
    group: &Group,
    operand: &'static str,
    source: &mut Source<'_>,
) -> Option<Construction<kinds::Plane>> {
    let plane = plane(group, operand, source)?;
    charge_unconfirmed_work_plane(group, operand, source);
    Some(plane)
}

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
        vec![ConstructionInput::coincident(
            source.members(Some(group), operand),
        )],
        Some(plane),
    ))
}

fn ends_at_geometry(span: &Span<Length>) -> bool {
    let Span::Between { start, end } = span else {
        return false;
    };
    [start, end]
        .iter()
        .any(|limit| matches!(***limit, Limit::ToGeometry { .. } | Limit::ToPoint(_)))
}

fn extent_word(prologue: DesignExtrudePrologue) -> Option<u32> {
    prologue
        .direction_face_extend_values()
        .map(|values| values[1])
}

fn unstated_measure_message(feature: &cadmpeg_ir::design::ids::FeatureId) -> String {
    format!(
        "Extrude {feature} leaves the symmetric span's measure unstated: the native record stores no symmetric measurement convention. The profile and face searches assume one (DR-78)."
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
    let mut stored = StoredSides::read(prologue, measures, faces);
    let assumed = target_side::settle(&mut stored, prologue, measures, faces, source);
    let StoredSides { reversed, extent } = stored;
    let last = match extent {
        StoredExtent::Between {
            end: StoredEnd::Target { side, .. },
            ..
        } => side,
        _ => 0,
    };
    let mut at_body = [false; 2];
    // The end face that shows the end lies in the stored direction.
    let is_shown = match &extent {
        StoredExtent::Between {
            end: StoredEnd::Target { group, side },
            sides: Sides::One,
            ..
        } => {
            let offset = measures.offsets[*side].as_ref();
            offset.is_none_or(|offset| offset.value == 0.0)
                && group.is_some_and(|group| shown_end::plane(group, source).is_some())
        }
        _ => false,
    };
    let (span, sides) = match extent {
        StoredExtent::Unread => (None, Sides::One),
        StoredExtent::Symmetric {
            distance,
            sign,
            measure,
        } => {
            let amount = distance.and_then(|distance| distance.length(sign));
            if amount.is_none() {
                source.unstated("the distance of the extent");
            } else if measure.is_none() {
                losses.push(
                    F3dLossCode::FeatureExtrudeSymmetricMeasureUnstated
                        .note(unstated_measure_message(source.feature))
                        .with_entity(source.feature.as_str()),
                );
            }
            let span = Span::symmetric_partial(amount, measure);
            (Some(span), Sides::Symmetric)
        }
        StoredExtent::Between { start, end, sides } => {
            let along = if reversed == Some(true) { -1.0 } else { 1.0 };
            let settled = reversed.is_some() && assumed.is_none();
            let mut limit = |end: StoredEnd<'_, ParameterId>, sign| match end {
                StoredEnd::Origin => Limit::AtOrigin,
                StoredEnd::Distance { number, sign, .. } => amount(number, sign, source),
                StoredEnd::Target { group, side } => {
                    at_body[side] = at_target::names_a_body(group, source);
                    let offset = measures.offsets[side].as_ref();
                    let sense = Sense { sign, settled };
                    to_group(group, (side, offset), sense, native_options, source, losses)
                }
                StoredEnd::Next => Limit::Next,
                StoredEnd::ThroughAll => Limit::ThroughAll,
            };
            let span = Span::between(limit(start, -along), limit(end, along));
            (Some(span), sides)
        }
    };
    if let Some(reading) = assumed.filter(|_| !is_shown) {
        losses.push(
            F3dLossCode::FeatureExtrudeTargetDirectionAssumed
                .note(format!(
                    "Extrude {} travels {reading} (DR-461).",
                    source.feature
                ))
                .with_entity(source.feature.as_str()),
        );
    }
    Extent {
        reversed,
        span,
        sides,
        last,
        at_body,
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

#[derive(Clone, Copy)]
struct Sense {
    sign: f64,
    settled: bool,
}

fn in_profile_frame(group: &Group, source: &Source<'_>) -> bool {
    let (read, scope) = (source.read, source.scope);
    let shared = || read.profile_frame(scope) == ProfileFrame::Shared;
    let work_plane = match group.members() {
        [member] => read.named_work_plane(scope, member.value),
        _ => None,
    };
    match work_plane {
        Some(plane) => {
            read.shares_profile_component(scope, plane)
                || (plane.product_owner == scope.product_owner && shared())
        }
        None => shared(),
    }
}

fn to_group(
    group: Option<&Group>,
    (side, offset): (usize, Option<&Measure>),
    sense: Sense,
    native_options: &mut NativeOptions,
    source: &mut Source<'_>,
    losses: &mut Vec<LossNote>,
) -> Limit<Length> {
    const TARGET: &str = "the target of the extent";
    let Some(group) = group else {
        source.unread.push(TARGET);
        return Limit::Unread;
    };
    charge_zero_offset(offset, "target offset", source);
    let offset = offset.filter(|offset| offset.value != 0.0);
    if let Some(mut plane) = travel_plane(group, TARGET, source) {
        if let Some(offset) = offset {
            match offset_plane(&mut plane, offset) {
                Some(normal)
                    if in_profile_frame(group, source) && faces_along(normal, 1.0, source) => {}
                Some(_) => losses.push(F3dLossCode::FeatureExtrudeTargetOffsetAssumed.note(format!(
                    "feature {}: the offset of a target of the extent is read along the normal of the target plane, which is not known to be the profile normal (DR-461).",
                    source.feature
                )).with_entity(source.feature.as_str())),
                None => keep_offset(side, offset, native_options, source),
            }
        }
        return Limit::ToPlane(plane);
    }
    if let Some(point) = limit_point::read(group, source) {
        if let Some(offset) = offset {
            let plane = point.offset_plane(offset, source);
            if let Some(plane) = plane.filter(|_| in_profile_frame(group, source)) {
                return Limit::ToPlane(plane);
            }
            keep_offset(side, offset, native_options, source);
        }
        return Limit::ToPoint(point.construction());
    }
    if let (None, Some(plane)) = (offset, shown_end::plane(group, source)) {
        return Limit::ToPlane(shown_end::state(group, plane, TARGET, source, losses));
    }
    let mut target = source.members(Some(group), TARGET);
    let limited = other_component::FaceLimit::Side(side);
    other_component::state(group, limited, &mut target, native_options, source);
    if offset.is_none() {
        outside_target::state(group, &mut target, source);
    }
    let offset = offset.and_then(|offset| {
        let turn = facing(group, source)
            .map(|(outward, normal)| ((outward.dot(normal) * sense.sign).signum(), sense.settled))
            .or_else(|| {
                let turn = target_side::turn_from_profile_face(group, offset.value, source)?;
                Some((turn, true))
            });
        match turn.and_then(|(turn, settled)| Some((offset.length(turn)?, settled))) {
            Some((distance, settled)) => {
                if !settled {
                    losses.push(F3dLossCode::FeatureExtrudeTargetOffsetAssumed.note(format!(
                        "feature {}: the offset of a target face of the extent is read along the outward normal of the face, and the places of the start and the targets do not settle the direction that its sign is relative to (DR-461).",
                        source.feature
                    )).with_entity(source.feature.as_str()));
                }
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

fn charge_zero_offset(offset: Option<&Measure>, operand: &str, source: &mut Source<'_>) {
    let Some(id) = offset
        .filter(|offset| offset.value == 0.0)
        .and_then(|offset| offset.parameter.as_ref())
    else {
        return;
    };
    let parameter = source
        .own_parameters()
        .find(|parameter| parameter.id == *id);
    source.charge_zero(parameter, operand);
}

fn offset_plane(plane: &mut Construction<kinds::Plane>, offset: &Measure) -> Option<Vector3> {
    let [input] = plane.inputs.as_mut_slice() else {
        return None;
    };
    let value = plane.resolved.as_ref()?;
    let distance = offset.length(1.0)?;
    let normal = Vector3::from(value.normal);
    let moved = PlaneValue {
        origin: FinitePoint3::new(value.origin.get().translated(normal, offset.value))?,
        ..value.clone()
    };
    input.role = Some(InputRole {
        subject: Subject::Whole,
        relation: Relation::Offset,
    });
    input.value = Some(ScalarDimension::Length(distance));
    plane.resolved = Some(moved);
    Some(normal)
}

fn faces_along(normal: Vector3, sign: f64, source: &Source<'_>) -> bool {
    let prologue = source.scope.extrude_prologue();
    let profile = prologue.and_then(|prologue| target_side::profile_plane(prologue, source));
    let expected = if sign < 0.0 {
        cadmpeg_ir::topology::Sense::Reversed
    } else {
        cadmpeg_ir::topology::Sense::Forward
    };
    profile.is_some_and(|(_, profile)| {
        crate::design::face_resolve::parallel_vectors(normal, profile, EPS_PARALLEL)
            == Some(expected)
    })
}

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

fn facing(group: &Group, source: &Source<'_>) -> Option<(Vector3, Vector3)> {
    const EPS_FACING: f64 = 1e-9;
    let outward = Vector3::from(source.read.face_plane(source.scope, group)?.normal);
    let normal = source.read.profile_normal_at_bodies(source.scope)?;
    let cosine = outward.dot(normal);
    if cosine.abs() <= EPS_FACING {
        return None;
    }
    Some((outward, normal))
}

fn starts_at_an_offset(
    prologue: DesignExtrudePrologue,
    measures: &Measures,
    faces: &LimitGroups<'_>,
) -> bool {
    let offset = measures.profile_offset.as_ref();
    offset.is_some_and(|offset| offset.value != 0.0)
        && match prologue.start() {
            DesignExtrudeStart::ProfilePlane => false,
            DesignExtrudeStart::OffsetProfilePlane => true,
            DesignExtrudeStart::FromFace => faces.start_absent,
        }
}

fn starts_parallel(
    origin: Option<&ExtrudeOrigin>,
    prologue: DesignExtrudePrologue,
    faces: &LimitGroups<'_>,
    source: &Source<'_>,
) -> bool {
    match (origin, &faces.start[..]) {
        (Some(ExtrudeOrigin::Offset(_)), _) => true,
        (Some(ExtrudeOrigin::Plane(_) | ExtrudeOrigin::Faces { .. }), [group]) => {
            facing(group, source)
                .or_else(|| target_side::facing(group, prologue, source))
                .is_some_and(|(outward, normal)| {
                    crate::design::face_resolve::parallel_vectors(outward, normal, EPS_PARALLEL)
                        .is_some()
                })
        }
        _ => false,
    }
}

fn origin(
    prologue: DesignExtrudePrologue,
    measures: &Measures,
    faces: &LimitGroups<'_>,
    reversed: Option<bool>,
    native_options: &mut NativeOptions,
    source: &mut Source<'_>,
    losses: &mut Vec<LossNote>,
) -> Option<ExtrudeOrigin> {
    const START: &str = "the start faces";
    let stored = measures.profile_offset.as_ref();
    let sign = if reversed == Some(true) { -1.0 } else { 1.0 };
    let offset = match prologue.start() {
        DesignExtrudeStart::ProfilePlane => return Some(ExtrudeOrigin::ProfilePlane),
        DesignExtrudeStart::OffsetProfilePlane => true,
        DesignExtrudeStart::FromFace => faces.start_absent,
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
            )).with_entity(source.feature.as_str()));
        }
        return offset.map(ExtrudeOrigin::Offset);
    }
    charge_zero_offset(stored, "start offset", source);
    let stored = stored.filter(|offset| offset.value != 0.0);
    if let [group] = faces.start[..] {
        if let Some(mut plane) = travel_plane(group, START, source) {
            if let Some(offset) = stored {
                match offset_plane(&mut plane, offset) {
                    Some(normal)
                        if in_profile_frame(group, source)
                            && (faces_along(normal, 1.0, source)
                                || faces_along(normal, -1.0, source)) => {}
                    Some(_) => losses.push(F3dLossCode::FeatureExtrudeStartOffsetDirectionAssumed.note(format!(
                        "Extrude {} reads its start offset along the normal of the start plane, which is not known to be parallel to the profile normal (DR-1085).",
                        source.feature
                    )).with_entity(source.feature.as_str())),
                    None => source.unstated("the start offset"),
                }
            }
            return Some(ExtrudeOrigin::Plane(plane));
        }
        if stored.is_none() {
            if let Some(point) = limit_point::read(group, source) {
                losses.push(F3dLossCode::FeatureExtrudeStartPointAssumed.note(format!(
                    "Extrude {} is assumed to start in the plane through the point that its start group selects, parallel to the profile plane (DR-480).",
                    source.feature
                )).with_entity(source.feature.as_str()));
                return Some(ExtrudeOrigin::Point(point.construction()));
            }
        }
    }
    let facing = match faces.start[..] {
        [group] => facing(group, source).or_else(|| target_side::facing(group, prologue, source)),
        _ => None,
    };
    let framed = matches!(faces.start[..], [group] if in_profile_frame(group, source));
    if stored.is_some() && (facing.is_none() || reversed.is_none() || !framed) {
        losses.push(F3dLossCode::FeatureExtrudeStartOffsetDirectionAssumed.note(format!(
            "Extrude {} states its start-face offset as a distance along the travel; its start face is not read as a plane that crosses the travel in the frame of the profile sketch, or its travel direction is not stated (DR-1085).",
            source.feature
        )).with_entity(source.feature.as_str()));
    }
    let [group] = faces.start[..] else {
        return Some(ExtrudeOrigin::Faces {
            faces: source.unread(START),
            offset: stored.and_then(|offset| offset.length(1.0)),
        });
    };
    let offset = stored.and_then(|offset| match facing {
        Some((outward, normal)) => {
            if crate::design::face_resolve::parallel_vectors(outward, normal, EPS_PARALLEL)
                .is_some()
            {
                let cosine = outward.dot(normal);
                offset.length((cosine * sign).signum())
            } else {
                let length = Length::new(offset.value)?;
                crate::history::extrude_face_offset::along_travel(
                    length,
                    outward,
                    normal.scale(sign),
                    EPS_PARALLEL,
                )
                .map(Dimension::Literal)
            }
        }
        None => offset.length(1.0),
    });
    let mut faces = source.members(Some(group), START);
    let limited = other_component::FaceLimit::Start;
    other_component::state(group, limited, &mut faces, native_options, source);
    Some(ExtrudeOrigin::Faces { faces, offset })
}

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
        )).with_entity(feature.as_str()));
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
        )).with_entity(feature.as_str()));
    }
    if let Some(target) = controls.shape_target {
        losses.push(F3dLossCode::FeatureExtrudeShapeTargetOrdinalAssumed.note(format!(
            "Extrude {feature} reads the value {} at offset {} as a through-all extent; the bytes also spell a shape target at that scope-reference ordinal (DR-4208A).",
            target.scope_reference_ordinal, target.scope_reference_ordinal_offset
        )).with_entity(feature.as_str()));
    }
}

fn assumptions(
    prologue: DesignExtrudePrologue,
    controls: Option<DesignExtrudeSideControls>,
    source: &Source<'_>,
    losses: &mut Vec<LossNote>,
) {
    use DesignExtrudeExtent as Form;
    let feature = &source.feature;
    if crate::design::decode::scopes::extrude::is_tapered_through_all(prologue)
        && !settles_tapered_through_all(prologue, controls, source.scope.has_typed_references())
    {
        losses.push(F3dLossCode::FeatureExtrudeThroughAllControlsAssumed.note(format!(
            "Extrude {feature} assumes that target option 1 preserves both through-all terminations and the independent side taper angles with these side controls and this reference spelling (DR-1197)."
        )).with_entity(feature.as_str()));
    }

    if let Some(edges) = source.read.swept_edges(source.scope) {
        losses.push(
            F3dLossCode::FeatureExtrudeSurfaceProfileAssumed
                .note(format!(
                    "Extrude {feature} takes native group {} as its surface profile (DR-328).",
                    edges.id
                ))
                .with_entity(feature.as_str()),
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
                | Form::TwoSidedThroughAllDistance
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
        )).with_entity(feature.as_str())),
        Some(Form::TwoSidedDistanceToFaceControlOne) => {
            losses.push(F3dLossCode::FeatureExtrudeFaceControlAssumed.note(format!(
                "Extrude {feature} assumes the second-side control preserves the face termination (DR-329)."
            )).with_entity(feature.as_str()));
        }
        _ => {}
    }
    if let Some(word) = open_distance_word(prologue) {
        losses.push(F3dLossCode::FeatureExtrudeOpaqueDistanceWordAssumed.note(format!(
            "Extrude {feature} reads the stored blind distance with an unspecified word at offset {} (DR-819).",
            word.byte_offset
        )).with_entity(feature.as_str()));
    }
}

fn settles_tapered_through_all(
    prologue: DesignExtrudePrologue,
    controls: Option<DesignExtrudeSideControls>,
    typed: bool,
) -> bool {
    use crate::design::decode::scopes::extrude::side_controls::SideSpelling;
    use crate::layout::current_extrude_tapered_through_all_tail as tail;

    SideSpelling::of(prologue, typed) == SideSpelling::Plain
        && controls.is_some_and(|controls| {
            (controls.first, controls.second_prefix, controls.second)
                == (tail::FIRST_CONTROL_VALUE, 0, tail::SECOND_CONTROL_VALUE)
        })
}

/// Charge each stored number and group that no limit and no start reads. An
/// unread extent has no limit that reads one.
fn unused(
    prologue: DesignExtrudePrologue,
    measures: &Measures,
    faces: &LimitGroups<'_>,
    source: &mut Source<'_>,
) {
    use DesignExtrudeExtent as Form;
    let extent = prologue.extent();
    let start = prologue.start();
    let along = matches!(
        extent,
        Some(
            Form::OneSidedDistance
                | Form::TwoSidedDistance
                | Form::TwoSidedDistanceThroughAll
                | Form::TwoSidedDistanceToFace
                | Form::TwoSidedDistanceToFaceControlOne
                | Form::TwoSidedTargetToDistanceOptionZero
                | Form::SymmetricDistance
        )
    );
    let against = match extent {
        Some(Form::TwoSidedDistance | Form::TwoSidedThroughAllDistance) => true,
        Some(Form::TwoSidedTargetToDistanceOptionZero) => measures.along.is_none(),
        _ => false,
    };
    let both = matches!(
        extent,
        Some(
            Form::TwoSidedToTargetsOptionZero
                | Form::TwoSidedToTargetsOptionTwo
                | Form::TwoSidedToFaces
        )
    );
    let targets = [
        both && faces.second_alone.is_none()
            || matches!(
                extent,
                Some(Form::TwoSidedTargetToDistanceOptionZero | Form::OneSidedToFace)
            ),
        both || matches!(
            extent,
            Some(
                Form::TwoSidedDistanceToFace
                    | Form::TwoSidedDistanceToFaceControlOne
                    | Form::TwoSidedThroughAllToFace
            )
        ),
    ];
    let nonzero =
        |measure: &Option<Measure>| measure.as_ref().is_some_and(|measure| measure.value != 0.0);
    let [first, second] = &measures.offsets;
    let groups = source.read.groups(source.scope);
    let ended = groups.iter().any(|group| {
        group.extrude_face_role() == Some(DesignExtrudeFaceRole::Termination)
            && (faces.ends.is_empty() || extent.is_none())
    });
    let body = matches!(
        extent,
        Some(
            Form::TwoSidedDistanceToFace
                | Form::TwoSidedDistanceToFaceControlOne
                | Form::TwoSidedToFaces
        )
    ) && groups.iter().any(|group| LimitGroups::shape(group));
    let (ended, body) = (
        ended && !faces.start_absent,
        body || ended && faces.start_absent,
    );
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

fn adds(prologue: DesignExtrudePrologue) -> bool {
    matches!(
        prologue.operation(),
        DesignExtrudeOperation::NewBody | DesignExtrudeOperation::Join
    )
}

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

fn draft(
    span: Option<&Span<Length>>,
    measures: &Measures,
    sides: Sides,
    from_origin: bool,
    native_options: &mut NativeOptions,
    source: &mut Source<'_>,
) -> Option<ExtrudeDraft> {
    let [first, second] = measures.tapers.each_ref().map(Option::as_ref);
    first.or(second)?;
    let (ends, symmetric) = match sides {
        Sides::One if second.is_none() => (Some([first, None]), false),
        Sides::Symmetric if second.is_none() => (Some([first, None]), true),
        Sides::Two | Sides::Ahead { last: 0 } => (Some([first, second]), false),
        Sides::Second => (Some([second, None]), false),
        Sides::Ahead { .. } => (Some([second, first]), false),
        Sides::One | Sides::Symmetric | Sides::Same => (None, false),
    };
    if ends.is_none() {
        source.unstated("the taper");
    }
    if let Some([end, start]) = ends.filter(|_| from_origin) {
        let angle = |taper: Option<&Measure>| taper.and_then(|taper| taper.angle(-1.0));
        return ExtrudeDraft::for_span(
            span,
            angle(end),
            angle(start),
            symmetric,
            Some(DraftNeutral::Origin),
            Some(HoleDraft::WithRegion),
        );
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

pub(super) fn resolve_symmetric_measures(
    ir: &mut cadmpeg_ir::CadIr,
    records: &super::records::Records,
    projected_scope: Option<&cadmpeg_ir::ids::ProductDefinitionId>,
    limits: &cadmpeg_core::decode::ResourceLimits,
    marks: &mut Vec<super::exactness::Mark>,
    losses: &mut Vec<LossNote>,
) {
    use std::collections::HashMap;

    use cadmpeg_ir::design::container::Container;
    use cadmpeg_ir::design::feature::FeatureOperation;
    use cadmpeg_ir::design::ops::shared::Span;
    use cadmpeg_ir::design::refs::Member;
    use cadmpeg_ir::identity_hash::FastBuildHasher;
    use cadmpeg_ir::queries::symmetric::SymmetricStartPolicy;
    use cadmpeg_ir::Exactness;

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

    let resolved = ir.resolve_symmetric_extrude_measures_with_policy(&requests, limits);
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
    let cleared = updates
        .iter()
        .map(|(_, feature, _)| feature.as_str().to_owned())
        .collect();
    withdraw_all(losses, &unstated_code, &cleared);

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
