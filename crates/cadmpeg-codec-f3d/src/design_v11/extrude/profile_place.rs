// SPDX-License-Identifier: Apache-2.0
//! The profile of an Extrude, and the profile and the axis of a Revolve, in
//! another component (f3d.md §3.1).

use cadmpeg_ir::design::construction::{ConstructionInput, InputReference};
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::selection::{Members, OrderedSelection, PickContext, Picked, Picks};
use cadmpeg_ir::transform::Transform;

use super::super::body::Source;
use super::super::read::ProfileReach;
use super::other_component::{frame, POSE_ROTATION, POSE_TRANSLATION_MM};
use crate::design::decode::operands::limit_places::selects_profile;
use crate::ids::document_prefix;
use crate::records::feature::extrude::profile_places::DesignProfilePlaces;
use crate::records::topology::extrude_selection::DesignOperandRole;

const HOLDER: &str = "the component that holds the profile selection";
const OPERAND_HOLDER: &str = "the component that holds a selection of the feature";

/// Where the component that holds the sketch of `profile` does not stand as it
/// stood at the pick, state that component in each pick and the stored placement
/// as a native option. The option replaces the present placement, so the picks
/// state no component without it.
pub(super) fn state(
    profile: &mut OrderedSelection,
    native_options: &mut NativeOptions,
    source: &mut Source<'_>,
) {
    let stored = source.scope.extrude_profile_places();
    let Picks::Named(members) = &profile.picks else {
        return;
    };
    let picks = members.as_slice();
    if stored.is_empty() || !document_prefix(&source.scope.id).is_empty() {
        return;
    }
    let groups = source.read.groups(source.scope).iter();
    let sole = groups.filter(|group| selects_profile(group)).count() == 1;
    let reach = match stored {
        [places] if sole => source.read.profile_reach(places, source.component, picks),
        _ => None,
    };
    let Some(reach) = reach else {
        if !source
            .read
            .profiles_stand(stored, source.component, picks, agree)
        {
            source.unread.push(HOLDER);
        }
        return;
    };
    if let Some(context) = place(&reach, HOLDER, native_options, source) {
        reached(profile, &context);
    }
}

/// As [`state`] for the profile and the axis of a Revolve, whose one option
/// places both. The value of the axis stays in the component that the picks of
/// the axis state.
pub(in crate::design_v11) fn state_revolve(
    profile: &mut OrderedSelection,
    axis: &mut ConstructionInput,
    native_options: &mut NativeOptions,
    source: &mut Source<'_>,
) {
    let stored = source.scope.operand_places.as_slice();
    if stored.is_empty() || !document_prefix(&source.scope.id).is_empty() {
        return;
    }
    let of = |role: DesignOperandRole| {
        let group = source.group(role)?.record_index;
        stored
            .iter()
            .find(|places| places.group_record_index == group)
    };
    let of_profile = of(DesignOperandRole::PROFILE);
    let of_axis = of(DesignOperandRole::ROLE_0X21);
    let profile_picks = named(profile);
    let axis_picks = match &axis.reference {
        Some(InputReference::Picks(selection)) => named(selection),
        _ => &[],
    };
    let picks = [profile_picks, axis_picks].concat();
    let reach = match (of_profile, of_axis) {
        (Some(places), Some(other))
            if places.own == other.own
                && places.source == other.source
                && !profile_picks.is_empty()
                && !axis_picks.is_empty()
                && axis_picks.iter().all(|pick| pick.witness.is_none()) =>
        {
            source.read.profile_reach(places, source.component, &picks)
        }
        _ => None,
    };
    let held = of_profile
        .into_iter()
        .chain(of_axis)
        .cloned()
        .collect::<Vec<_>>();
    let stands = match &reach {
        Some(_) => stored
            .iter()
            .filter(|places| !held.contains(places))
            .all(|places| stands(places, source)),
        None => {
            stored.iter().all(|places| stands(places, source))
                && (held.is_empty()
                    || picks.is_empty()
                    || source
                        .read
                        .profiles_stand(&held, source.component, &picks, agree))
        }
    };
    if !stands {
        source.unread.push(OPERAND_HOLDER);
    }
    let context = reach.and_then(|reach| place(&reach, OPERAND_HOLDER, native_options, source));
    if let Some(context) = context {
        reached(profile, &context);
        if let Some(InputReference::Picks(selection)) = &mut axis.reference {
            reached(selection, &context);
        }
    }
}

/// Charge the operands of a feature other than a Revolve that lie in another
/// component, where that component does not stand as it stood at the pick.
pub(in crate::design_v11) fn charge(source: &mut Source<'_>) {
    let stored = source.scope.operand_places.as_slice();
    if document_prefix(&source.scope.id).is_empty()
        && !stored.iter().all(|places| stands(places, source))
    {
        source.unread.push(OPERAND_HOLDER);
    }
}

fn stands(places: &DesignProfilePlaces, source: &Source<'_>) -> bool {
    source
        .read
        .place_stands(places, (source.component, None), agree)
}

fn named(selection: &OrderedSelection) -> &[Picked] {
    match &selection.picks {
        Picks::Named(members) => members.as_slice(),
        _ => &[],
    }
}

/// Where the component of `reach` does not stand as it stood at the pick, keep
/// the stored placement as a native option, and give the context of its picks.
fn place(
    reach: &ProfileReach,
    holder: &'static str,
    native_options: &mut NativeOptions,
    source: &mut Source<'_>,
) -> Option<PickContext> {
    if reach
        .present
        .is_some_and(|present| agree(present, reach.picked))
    {
        return None;
    }
    let rigid = reach.picked.is_proper_rigid();
    let Some(placement) = rigid.then(|| frame(reach.picked)).flatten() else {
        source.unread.push(holder);
        return None;
    };
    source
        .unread
        .push("the placement of the component of the profile at the pick, which f3d:ProfilePlacement holds");
    native_options.insert(
        cadmpeg_ir::codec_name!("f3d:ProfilePlacement"),
        NativeOption::Frame(placement),
    );
    Some(reach.context.clone())
}

/// State `context` in each pick of `selection`.
fn reached(selection: &mut OrderedSelection, context: &PickContext) {
    let picks = named(selection).iter().map(|pick| Picked {
        context: Some(context.clone()),
        ..pick.clone()
    });
    if let Ok(members) = Members::new(picks.collect()) {
        selection.picks = Picks::Named(members);
    }
}

fn agree(present: Transform, picked: Transform) -> bool {
    present.agrees_with(picked, POSE_TRANSLATION_MM, POSE_ROTATION)
}
