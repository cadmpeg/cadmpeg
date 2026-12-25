// SPDX-License-Identifier: Apache-2.0
//! The groups of the faces of a written sheet body that shared edges or
//! vertices join.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::ids::ShellId;
use cadmpeg_ir::topology::{Body, Face, FaceBoundary, Shell};

/// The faces of `shells`, the shells of one sheet body, in their connected
/// groups, `groups` giving the group of each face of `faces`. A group can hold
/// faces of several shells. A shell with a face that states no boundary is one
/// group.
pub(super) fn joined_groups<'a>(
    faces: &'a [Face],
    groups: &[usize],
    shells: &[&Shell],
) -> Vec<Vec<&'a Face>> {
    let shells = shells
        .iter()
        .map(|shell| &shell.id)
        .collect::<BTreeSet<_>>();
    let members = || {
        groups
            .iter()
            .zip(faces)
            .filter(|(_, face)| shells.contains(&face.shell))
    };
    let unbounded = members()
        .filter(|(_, face)| face.loops.boundary().is_none_or(FaceBoundary::is_empty))
        .map(|(_, face)| &face.shell)
        .collect::<BTreeSet<_>>();
    let mut joined: BTreeMap<(usize, Option<&ShellId>), Vec<&Face>> = BTreeMap::new();
    let mut kept: BTreeMap<&ShellId, usize> = BTreeMap::new();
    for (group, face) in members() {
        let key = if unbounded.contains(&face.shell) {
            let first = *kept.entry(&face.shell).or_insert(*group);
            (first, Some(&face.shell))
        } else {
            (*group, None)
        };
        joined.entry(key).or_default().push(face);
    }
    joined.into_values().collect()
}

/// What the write of the sheet `body` in `written` shells says of `shells`,
/// its own: `None` where its one shell is written as one.
pub(super) fn regrouped(body: &Body, shells: &[&Shell], written: usize) -> Option<String> {
    let own = match shells {
        [shell] if written > 1 => format!("shell {} of body {}", shell.id, body.id),
        [_] | [] => return None,
        _ => format!("body {}, which has {} shells,", body.id, shells.len()),
    };
    Some(if written > 1 {
        format!("{own} was written as {written} shells, one for each group of faces that shared edges or vertices join; each reads back as a sheet body of its own")
    } else {
        format!("{own} was written as one shell, since shared edges or vertices join all its faces")
    })
}
