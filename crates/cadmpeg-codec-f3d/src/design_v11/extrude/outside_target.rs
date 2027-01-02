// SPDX-License-Identifier: Apache-2.0
//! The target of an Extrude in a design that the file inserts (f3d.md §3.1).

use cadmpeg_ir::design::refs::EntityRef;
use cadmpeg_ir::design::selection::{Members, Picked, Picks, SetSelection};
use cadmpeg_ir::Exactness;

use super::super::body::Source;
use super::Group;
use crate::loss::F3dLossCode;

/// State in `picks` the face of an inserted design that the target of `group`
/// names, and the occurrence that holds it.
pub(super) fn state(group: &Group, picks: &mut SetSelection, source: &mut Source<'_>) {
    let named = source
        .scope
        .extrude_outside_targets()
        .iter()
        .find(|target| target.group_record_index == group.record_index);
    let found = named.and_then(|target| {
        source
            .read
            .outside_face(source.scope, target, source.component)
    });
    let (Some((context, outside)), Picks::Named(members)) = (found, &picks.picks) else {
        return;
    };
    let [pick] = members.as_slice() else {
        return;
    };
    if pick.context.is_some() || pick.resolved.is_some() {
        return;
    }
    let Ok(members) = Members::new(vec![Picked {
        context: Some(context),
        resolved: Some(vec![EntityRef::Face(outside.face.clone())]),
        resolution: None,
        ..pick.clone()
    }]) else {
        return;
    };
    picks.picks = Picks::Named(members);
    source.assume(
        F3dLossCode::FeatureExtrudeTargetExternalFinalStateAssumed,
        format_args!(
            "a side of the extent ends at the face {} of the final state of the design that the occurrence {} inserts, which the target recipe names and in whose plane the stored step ends; this face is assumed to be the selected one (DR-6586)",
            outside.face, outside.occurrence
        ),
    );
    source.mark(
        "value.span.end.value.target.picks.value.0.resolved",
        Exactness::Inferred,
    );
}
