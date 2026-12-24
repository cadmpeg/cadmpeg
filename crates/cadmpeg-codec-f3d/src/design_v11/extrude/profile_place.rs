// SPDX-License-Identifier: Apache-2.0
//! The profile of an Extrude in another component (f3d.md §3.1).

use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::selection::{Members, OrderedSelection, Picked, Picks};
use cadmpeg_ir::transform::Transform;

use super::super::body::Source;
use super::other_component::{frame, POSE_ROTATION, POSE_TRANSLATION_MM};
use crate::design::decode::operands::limit_places::selects_profile;
use crate::ids::document_prefix;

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
    let of_sketches = picks
        .iter()
        .filter(|pick| source.read.picked_sketch(pick).is_some())
        .count();
    if stored.is_empty() || of_sketches == 0 || !document_prefix(&source.scope.id).is_empty() {
        return;
    }
    let groups = source.read.groups(source.scope).iter();
    let sole = groups.filter(|group| selects_profile(group)).count() == 1;
    let reach = match stored {
        [places] if sole && of_sketches == picks.len() => {
            source.read.profile_reach(places, source.component, picks)
        }
        _ => Err(()),
    };
    let reach = match reach {
        Ok(None) => return,
        Ok(Some(reach)) => reach,
        Err(()) => {
            let stands = stored.iter().all(|places| {
                source
                    .read
                    .profile_stands(places, source.component, picks, agree)
            });
            if !stands {
                source
                    .unread
                    .push("the component that holds the profile selection");
            }
            return;
        }
    };
    if reach
        .present
        .is_some_and(|present| agree(present, reach.picked))
    {
        return;
    }
    let rigid = reach.picked.is_proper_rigid();
    let Some(placement) = rigid.then(|| frame(reach.picked)).flatten() else {
        source
            .unread
            .push("the component that holds the profile selection");
        return;
    };
    source
        .unread
        .push("the placement of the component of the profile at the pick, which f3d:ProfilePlacement holds");
    native_options.insert(
        cadmpeg_ir::codec_name!("f3d:ProfilePlacement"),
        NativeOption::Frame(placement),
    );
    let picks = picks.iter().map(|pick| Picked {
        context: Some(reach.context.clone()),
        ..pick.clone()
    });
    if let Ok(members) = Members::new(picks.collect()) {
        profile.picks = Picks::Named(members);
    }
}

fn agree(present: Transform, picked: Transform) -> bool {
    present.agrees_with(picked, POSE_TRANSLATION_MM, POSE_ROTATION)
}
