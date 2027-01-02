// SPDX-License-Identifier: Apache-2.0
//! The profile of an Extrude, the profile and the axis of a Revolve, the Sketch
//! geometry of a Sweep, a Loft and a flange, and the Sketch curves that split a
//! body or faces, in another component (f3d.md §3.1).

use std::collections::BTreeSet;

use cadmpeg_ir::design::construction::{ConstructionInput, InputReference};
use cadmpeg_ir::design::names::NativeNameValue;
use cadmpeg_ir::design::ops::body::{Split, SplitMethod, SplitMode, SplitTool};
use cadmpeg_ir::design::options::{NativeOption, NativeOptions, ProjectionDirection};
use cadmpeg_ir::design::selection::{
    MemberOrder, Members, NativeOwner, OrderedSelection, PickContext, PickTarget, Picked, Picks,
    Selection,
};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::UnitVector3;
use cadmpeg_ir::transform::Transform;

use super::super::body::Source;
use super::super::read::{LimitReach, ProfileReach};
use super::other_component::frame;
use crate::design::decode::operands::limit_places::{common_places, selects_profile};
use crate::loss::F3dLossCode;
use crate::xref::operation_pose::agree;
use cadmpeg_f3d_native::records::feature::extrude::profile_places::DesignProfilePlaces;
use cadmpeg_f3d_native::records::feature::split_face::DesignSplitFaceMethod;
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup;
use cadmpeg_f3d_native::records::topology::extrude_selection::DesignOperandRole;

const HOLDER: &str = "the component that holds the profile selection";
const OPERAND_HOLDER: &str = "the component that holds a selection of the feature";

/// The operand whose placement at the pick a feature keeps.
#[derive(Clone, Copy)]
enum Placed {
    Profile,
    Tool,
}

/// State the component of the Sketch of `profile`. Returns the placement that
/// takes the Sketch into the component of the Extrude, where the Extrude states it.
pub(super) fn state(
    profile: &mut OrderedSelection,
    native_options: &mut NativeOptions,
    source: &mut Source<'_>,
) -> Option<Transform> {
    let stored = source.scope.extrude_profile_places();
    let Picks::Named(members) = &profile.picks else {
        return None;
    };
    let picks = members.as_slice();
    // The Extrude itself owns the sketch of a cap profile.
    if stored.is_empty() || source.scope.extrude_cap_profile().is_some() {
        return None;
    }
    let groups = source.read.groups(source.scope).iter();
    let count = groups.filter(|group| selects_profile(group)).count();
    let common = common_places(stored.iter()).filter(|_| stored.len() == count);
    if lacks_component(picks, source) {
        let covered = stored.iter().filter(|_| common.is_some());
        let covered = covered.collect::<Vec<_>>();
        return state_without_component(stored, &covered, picks, (HOLDER, native_options), source);
    }
    let reach =
        common.and_then(|places| source.read.profile_reach(places, source.component, picks));
    let Some(reach) = reach else {
        if !needs_no_context(stored, picks, source) {
            source.unread.push(HOLDER);
        }
        return None;
    };
    let context = place(&reach, (HOLDER, Placed::Profile), native_options, source)?;
    reached(profile, &context);
    Some(reach.picked)
}

/// Whether the feature belongs to an archive member, and it or one of `picks`
/// states no component. A pick states one through its Sketch.
fn lacks_component(picks: &[Picked], source: &Source<'_>) -> bool {
    source.lacks_member_component()
        || source.is_of_member() && !source.read.sketches_state_component(picks)
}

/// Keep the placement at the pick for a selection of an archive member where
/// the feature or its Sketch states no component. The present placements then reach no reader,
/// and a component that stands as at the pick needs the placement as well.
/// `covered` are the entries of `stored` for the groups of `picks`; they give
/// one placement. Returns the placement that the feature keeps.
fn state_without_component(
    stored: &[DesignProfilePlaces],
    covered: &[&DesignProfilePlaces],
    picks: &[Picked],
    (holder, native_options): (&'static str, &mut NativeOptions),
    source: &mut Source<'_>,
) -> Option<Transform> {
    let sole = covered.first();
    let confirmed = sole.and_then(|places| {
        source
            .read
            .member_places_confirmed(source.scope, places, source.home(), picks)
    });
    let picked = sole
        .filter(|places| confirmed != Some(false) && !coincides(places))
        .and_then(|places| places.source.placement_in(&places.own));
    let kept =
        picked.filter(|picked| state_placement(*picked, Placed::Profile, native_options, source));
    let stated = kept.is_some();
    let placed = stored
        .iter()
        .all(|places| coincides(places) || stated && covered.contains(&places));
    if !placed || confirmed == Some(false) || stated && confirmed.is_none() {
        source.unread.push(holder);
    }
    kept
}

/// Whether the component of the selection and the component of the feature had
/// one frame at the pick.
fn coincides(places: &DesignProfilePlaces) -> bool {
    places
        .source
        .placement_in(&places.own)
        .is_some_and(|picked| agree(Transform::identity(), picked))
}

/// Whether `picks` need no context: the component of each one and the component
/// of the feature had one frame at the pick, and they have it now.
fn needs_no_context(stored: &[DesignProfilePlaces], picks: &[Picked], source: &Source<'_>) -> bool {
    stored.iter().all(coincides)
        && source
            .read
            .profiles_stand(stored, source.component, picks, agree)
}

/// Whether `pick` states the component that holds it. The context of a datum is
/// stated after the operation is read.
fn states_component(pick: &Picked, source: &Source<'_>) -> bool {
    let PickTarget::Datum { feature, .. } = &pick.target else {
        return pick.context.is_some();
    };
    pick.context.is_some()
        || source
            .read
            .datum_reach(
                source.scope,
                source.component,
                (feature, picked_record(pick)),
            )
            .is_some_and(|reach| reach.context.is_some())
}

/// The record that names `pick`.
pub(in crate::design_v11) fn picked_record(pick: &Picked) -> Option<u32> {
    let NativeNameValue::Integers(values) = &pick.native.as_ref()?.value else {
        return None;
    };
    let [record] = values.as_slice() else {
        return None;
    };
    u32::try_from(*record).ok()
}

/// State the faces of another component that the picks of `profile` select: the
/// occurrence that holds them, and their outward surfaces in its frame. Returns whether
/// each pick has one.
pub(super) fn state_faces(
    profile: &mut OrderedSelection,
    native_options: &mut NativeOptions,
    source: &mut Source<'_>,
) -> bool {
    let faces = source.scope.extrude_profile_faces();
    let Some(first) = faces.first() else {
        return false;
    };
    let Some(LimitReach {
        context,
        placement,
        own_confirmed,
        own_stated,
    }) = source
        .read
        .profile_face_reach(first, source.component, source.home())
    else {
        return false;
    };
    let picks = named(profile)
        .iter()
        .map(|pick| {
            let record = picked_record(pick)?;
            let face = faces.iter().find(|face| face.record_index == record)?;
            Some(Picked {
                context: context.clone(),
                witness: Some(face.face.outward_witness()),
                ..pick.clone()
            })
        })
        .collect::<Option<Vec<_>>>();
    let Some(members) = picks.and_then(|picks| Members::new(picks).ok()) else {
        return false;
    };
    profile.picks = Picks::Named(members);
    let slots = faces.iter().map(|face| face.face.slot).collect::<Vec<_>>();
    source.assume(
        F3dLossCode::FeatureFaceRecipeOwnNameAssumed,
        format_args!(
            "the profile selects the faces {slots:?} of state {} of BREP stream {} by the persistent names of its recipes; they lie in another component (DR-335)",
            first.state_id, first.brep_source
        ),
    );
    let Some(picked) = first.target.placement_in(&first.own) else {
        source.unread.push(HOLDER);
        return true;
    };
    let stands = placement.is_some_and(|present| agree(present, picked));
    if stands && own_stated && own_confirmed == Some(true) {
        return true;
    }
    let stated = own_confirmed != Some(false)
        && state_placement(picked, Placed::Profile, native_options, source);
    if !stated || own_confirmed.is_none() {
        source.unread.push(HOLDER);
    }
    true
}

/// Charge the profile whose faces in another component [`state_faces`] does not
/// state.
pub(super) fn charge_unplaced_faces(source: &Source<'_>, losses: &mut Vec<LossNote>) {
    if !source.scope.extrude_profile_faces().is_empty() {
        losses.push(F3dLossCode::FeatureProfileRegionUnresolved.note(format!(
            "Feature {} keeps its profile as a native pick: the occurrence of the component that holds its faces does not read.",
            source.feature
        )).with_entity(source.feature.as_str()));
    }
}

pub(in crate::design_v11) fn state_revolve(
    profile: &mut OrderedSelection,
    axis: &mut ConstructionInput,
    native_options: &mut NativeOptions,
    source: &mut Source<'_>,
) {
    let stored = source.scope.operand_places.as_slice();
    if stored.is_empty() {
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
    let pair = match (of_profile, of_axis) {
        (Some(places), Some(other))
            if places.own == other.own
                && places.source == other.source
                && !profile_picks.is_empty()
                && !axis_picks.is_empty()
                && axis_picks.iter().all(|pick| pick.witness.is_none()) =>
        {
            Some([places, other])
        }
        _ => None,
    };
    if lacks_component(&picks, source) {
        let covered: &[_] = match &pair {
            Some(pair) => pair,
            None => &[],
        };
        state_without_component(
            stored,
            covered,
            &picks,
            (OPERAND_HOLDER, native_options),
            source,
        );
        return;
    }
    let reach =
        pair.and_then(|[places, _]| source.read.profile_reach(places, source.component, &picks));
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
            let have_one_frame = || {
                [(of_profile, profile_picks), (of_axis, axis_picks)]
                    .into_iter()
                    .filter(|(_, picks)| {
                        picks.is_empty() || !picks.iter().all(|pick| states_component(pick, source))
                    })
                    .filter_map(|(places, _)| places)
                    .all(coincides)
            };
            stored.iter().all(|places| stands(places, source))
                && (held.is_empty()
                    || picks.is_empty()
                    || have_one_frame()
                        && source
                            .read
                            .profiles_stand(&held, source.component, &picks, agree))
        }
    };
    if !stands {
        source.unread.push(OPERAND_HOLDER);
    }
    let context = reach.and_then(|reach| {
        place(
            &reach,
            (OPERAND_HOLDER, Placed::Profile),
            native_options,
            source,
        )
    });
    if let Some(context) = context {
        reached(profile, &context);
        if let Some(InputReference::Picks(selection)) = &mut axis.reference {
            reached(selection, &context);
        }
    }
}

/// State the component of the Sketch curves that split a body or faces. Returns
/// the record of their operand group where it stores two places, and charges the
/// places that the owners do not confirm and that do not stand.
pub(in crate::design_v11) fn state_split(
    split: &mut Split,
    source: &mut Source<'_>,
) -> Option<u32> {
    let Split {
        mode:
            SplitMode::ByTools {
                tools: SplitTool::Geometry { tools, .. },
                method,
                ..
            },
        native_options,
        ..
    } = split
    else {
        return None;
    };
    let picks = named(tools);
    let are_curves = picks.iter().all(|pick| {
        pick.context.is_none()
            && matches!(
                pick.target,
                PickTarget::SketchEntity(_) | PickTarget::SpatialSketchEntity(_)
            )
    });
    if !are_curves || lacks_component(picks, source) {
        return None;
    }
    let record = picked_record(picks.first()?)?;
    let group = source.read.groups(source.scope).iter().find(|group| {
        let mut members = group.members().iter();
        members.any(|member| member.value == record)
    })?;
    let record = group.record_index;
    let mut stored = source.scope.operand_places.iter();
    let places = stored.find(|places| places.group_record_index == record)?;
    let Some(reach) = source.read.profile_reach(places, source.component, picks) else {
        let stored = std::slice::from_ref(places);
        if !needs_no_context(stored, picks, source) {
            source.unread.push(OPERAND_HOLDER);
        }
        return Some(record);
    };
    let context = place(
        &reach,
        (OPERAND_HOLDER, Placed::Tool),
        native_options,
        source,
    );
    if let Some(context) = context {
        reached(tools, &context);
        if sweeps_along_normals(source) {
            if let Some(SplitMethod::Project(direction)) = method {
                if let ProjectionDirection::Along(along) = direction.as_mut() {
                    along.resolved = along
                        .resolved
                        .and_then(|normal| placed_direction(normal, reach.picked));
                }
            }
        }
    }
    Some(record)
}

/// Whether the `Split` sweeps its curves along the normals of their Sketches. It
/// stores every other direction itself.
fn sweeps_along_normals(source: &Source<'_>) -> bool {
    source.scope.split_face_operation().is_some_and(|stored| {
        matches!(
            stored.method(),
            DesignSplitFaceMethod::SurfaceIntersection { .. }
        )
    })
}

/// `direction` of the component of a Sketch in the component of the feature,
/// where `placement` takes the one into the other.
pub(super) fn placed_direction(
    direction: UnitVector3,
    placement: Transform,
) -> Option<UnitVector3> {
    UnitVector3::new(placement.apply_vector(*direction.as_raw())?.get())
}

/// The selection of the members of `group` in a Sweep, a Loft or a flange, with
/// the component that holds their Sketch geometry.
pub(in crate::design_v11) fn members<O: MemberOrder>(
    group: &DesignConstructionOperandGroup,
    operand: &'static str,
    source: &mut Source<'_>,
) -> Selection<O> {
    let mut selection = source.members(Some(group), operand);
    state_group(&mut selection, group, source);
    selection
}

/// State the component of the Sketch geometry that `group` of a Sweep, a Loft or
/// a flange selects, where both components stand as at the pick. [`charge`]
/// reports the group that needs a context and gets none here.
pub(in crate::design_v11) fn state_group<O: MemberOrder>(
    selection: &mut Selection<O>,
    group: &DesignConstructionOperandGroup,
    source: &mut Source<'_>,
) {
    let record = group.record_index;
    let mut stored = source.scope.operand_places.iter();
    let Some(places) = stored.find(|places| places.group_record_index == record) else {
        return;
    };
    let picks = named(selection);
    if source.is_of_member() || !picks.iter().any(is_sketch_geometry) {
        return;
    }
    let settled = match source.read.profile_reach(places, source.component, picks) {
        Some(reach) => {
            let stands = reach
                .present
                .is_some_and(|present| agree(present, reach.picked));
            if stands && !agree(Transform::identity(), reach.picked) {
                reached(selection, &reach.context);
            }
            stands
        }
        None => needs_no_context(std::slice::from_ref(places), picks, source),
    };
    source.sketch_groups.insert(record, settled);
}

fn is_sketch_geometry(pick: &Picked) -> bool {
    pick.context.is_none()
        && matches!(
            pick.target,
            PickTarget::Sketch(_)
                | PickTarget::SketchRegion { .. }
                | PickTarget::SketchEntity(_)
                | PickTarget::SpatialSketchEntity(_)
                | PickTarget::Native {
                    within: Some(NativeOwner::Sketch(_) | NativeOwner::SpatialSketch(_)),
                }
        )
}

/// Charge the operand groups that need a context and have none. The groups
/// `standing` state one that gives the placement at the pick.
pub(in crate::design_v11) fn charge(standing: &BTreeSet<u32>, source: &mut Source<'_>) {
    let stored = source.scope.operand_places.iter();
    let mut stored = stored.filter(|places| !standing.contains(&places.group_record_index));
    let settled = |places: &DesignProfilePlaces| {
        let stated = source.sketch_groups.get(&places.group_record_index);
        stated.copied().unwrap_or_else(|| stands(places, source))
    };
    if !stored.all(settled) {
        source.unread.push(OPERAND_HOLDER);
    }
}

/// Whether an operand group whose picks state no context needs none. In an
/// archive member nothing shows that the picks state their component, so only
/// one frame at the pick settles it.
fn stands(places: &DesignProfilePlaces, source: &Source<'_>) -> bool {
    if source.is_of_member() {
        return coincides(places);
    }
    source
        .read
        .place_stands(places, (source.component, None), agree)
}

fn named<O: MemberOrder>(selection: &Selection<O>) -> &[Picked] {
    match &selection.picks {
        Picks::Named(members) => members.as_slice(),
        _ => &[],
    }
}

/// The context that places the component of an operand, where that component
/// stands in another frame than the feature or has moved since the pick.
fn place(
    reach: &ProfileReach,
    (holder, placed): (&'static str, Placed),
    native_options: &mut NativeOptions,
    source: &mut Source<'_>,
) -> Option<PickContext> {
    if reach
        .present
        .is_some_and(|present| agree(present, reach.picked))
    {
        // A component in the frame of the feature needs no context (DR-4719).
        return (!agree(Transform::identity(), reach.picked)).then(|| reach.context.clone());
    }
    if !state_placement(reach.picked, placed, native_options, source) {
        source.unread.push(holder);
        return None;
    }
    Some(reach.context.clone())
}

/// Keep the placement `picked` of the component of `placed` at the pick.
/// Returns whether it is rigid; no other one is kept.
fn state_placement(
    picked: Transform,
    placed: Placed,
    native_options: &mut NativeOptions,
    source: &mut Source<'_>,
) -> bool {
    let rigid = picked.is_proper_rigid();
    let Some(placement) = rigid.then(|| frame(picked)).flatten() else {
        return false;
    };
    let (name, kept) = match placed {
        Placed::Profile => (
            cadmpeg_ir::codec_name!("f3d:ProfilePlacement"),
            "the placement of the component of the profile at the pick, which f3d:ProfilePlacement holds",
        ),
        Placed::Tool => (
            cadmpeg_ir::codec_name!("f3d:ToolPlacement"),
            "the placement of the component of the splitting tool at the pick, which f3d:ToolPlacement holds",
        ),
    };
    source.unread.push(kept);
    native_options.insert(name, NativeOption::Frame(placement));
    true
}

fn reached<O: MemberOrder>(selection: &mut Selection<O>, context: &PickContext) {
    let picks = named(selection).iter().map(|pick| Picked {
        context: Some(context.clone()),
        ..pick.clone()
    });
    if let Ok(members) = Members::new(picks.collect()) {
        selection.picks = Picks::Named(members);
    }
}
