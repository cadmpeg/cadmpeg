// SPDX-License-Identifier: Apache-2.0
//! The groups of the faces of a written sheet body that shared edges or
//! vertices join.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::document::Topology;
use cadmpeg_ir::ids::ShellId;
use cadmpeg_ir::topology::{Body, BodyKind, Face, FaceBoundary, Shell};

/// The faces of `geometry` in their order, each face of a sheet body in the
/// first shell of its region. Faces that connect are then in one group, also
/// where the document states them in different shells.
pub(super) fn one_shell_per_sheet(geometry: &Topology) -> Cow<'_, [Face]> {
    let sheets = geometry
        .bodies
        .iter()
        .filter(|body| body.kind == BodyKind::Sheet)
        .map(|body| &body.id)
        .collect::<BTreeSet<_>>();
    let mut firsts = BTreeMap::<&ShellId, &ShellId>::new();
    for region in &geometry.regions {
        if !sheets.contains(&region.body) {
            continue;
        }
        let mut shells = region.stated_shells();
        if let Some(first) = shells.next() {
            firsts.extend(shells.map(|shell| (shell, first)));
        }
    }
    if firsts.is_empty() {
        return Cow::Borrowed(&geometry.faces);
    }
    let mut faces = geometry.faces.clone();
    for face in &mut faces {
        if let Some(first) = firsts.get(&face.shell) {
            face.shell = (*first).clone();
        }
    }
    Cow::Owned(faces)
}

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
