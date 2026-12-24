// SPDX-License-Identifier: Apache-2.0
//! The groups of the faces of a written shell that shared edges or vertices
//! join.

use std::collections::BTreeMap;

use cadmpeg_ir::ids::ShellId;
use cadmpeg_ir::topology::{Face, FaceBoundary};

/// The faces of `shell` in their connected groups, `groups` giving the group
/// of each face of `faces`. Fewer than two faces, or a face that states no
/// boundary, are one group.
pub(super) fn joined_groups<'a>(
    faces: &'a [Face],
    groups: &[usize],
    shell: &ShellId,
) -> Vec<Vec<&'a Face>> {
    let members = || {
        groups
            .iter()
            .zip(faces)
            .filter(|(_, face)| &face.shell == shell)
    };
    if members().nth(1).is_none()
        || members().any(|(_, face)| face.loops.boundary().is_none_or(FaceBoundary::is_empty))
    {
        return vec![members().map(|(_, face)| face).collect()];
    }
    let mut joined: BTreeMap<usize, Vec<&Face>> = BTreeMap::new();
    for (group, face) in members() {
        joined.entry(*group).or_default().push(face);
    }
    joined.into_values().collect()
}
