// SPDX-License-Identifier: Apache-2.0
//! Faces that shared edges join, and the body kind that the closed groups give.

use std::collections::HashMap;
use std::hash::Hash;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::disjoint_set;
use cadmpeg_ir::topology::BodyKind;

/// The faces of one body, grouped over shared edges.
pub(crate) struct FaceGroups {
    /// The group of each face. Groups are numbered in the order of their first
    /// faces.
    pub(crate) labels: Vec<usize>,
    pub(crate) count: usize,
    /// Solid when each group has an edge and each of its edges has two uses.
    /// General when only some groups do, or an edge has more than two uses.
    pub(crate) kind: BodyKind,
}

/// Groups `face_count` faces from `uses`, one `(face, edge)` for each use of an
/// edge by a face.
pub(crate) fn face_groups<E: Copy + Eq + Hash>(
    ctx: &DecodeContext<'_>,
    face_count: usize,
    uses: &[(usize, E)],
) -> Result<FaceGroups, CodecError> {
    let labels = disjoint_set::labels(face_count, uses.iter().copied());
    let count = labels.iter().max().map_or(0, |&label| label + 1);
    let mut edges = HashMap::<E, (usize, usize)>::new();
    for &(face, edge) in uses {
        edges.entry(edge).or_insert((labels[face], 0)).1 += 1;
    }
    // Whether each group has an edge, and whether each of its edges is closed.
    let mut groups = ctx.alloc_filled(count, (false, true), "catia_face_group_closure")?;
    let mut branched = false;
    for &(group, uses) in edges.values() {
        groups[group].0 = true;
        groups[group].1 &= uses == 2;
        branched |= uses > 2;
    }
    let closed = groups
        .iter()
        .filter(|(edges, closed)| *edges && *closed)
        .count();
    let kind = if branched {
        BodyKind::General
    } else {
        kind_of_closed_groups(closed, count)
    };
    Ok(FaceGroups {
        labels,
        count,
        kind,
    })
}

/// The kind of a body of `groups` face groups of which `closed` bound a volume.
pub(crate) fn kind_of_closed_groups(closed: usize, groups: usize) -> BodyKind {
    match closed {
        0 => BodyKind::Sheet,
        _ if closed == groups => BodyKind::Solid,
        _ => BodyKind::General,
    }
}

#[cfg(test)]
mod tests {
    use cadmpeg_ir::topology::BodyKind;

    use super::face_groups;

    #[test]
    fn faces_are_grouped_by_shared_edges_and_the_closed_groups_give_the_kind() {
        crate::test_support::with_service_context(|ctx| {
            let kind = |faces, uses: &[(usize, u32)]| {
                let groups = face_groups(ctx, faces, uses).expect("face groups");
                (groups.labels, groups.count, groups.kind)
            };
            assert_eq!(
                kind(3, &[(2, 7), (0, 8), (2, 8), (1, 9)]),
                (vec![0, 1, 0], 2, BodyKind::Sheet)
            );
            assert_eq!(
                kind(2, &[(0, 1), (1, 1), (0, 2), (1, 2)]),
                (vec![0, 0], 1, BodyKind::Solid)
            );
            assert_eq!(
                kind(2, &[(0, 1), (0, 1), (1, 2)]),
                (vec![0, 1], 2, BodyKind::General)
            );
            assert_eq!(
                kind(1, &[(0, 1), (0, 1), (0, 1)]),
                (vec![0], 1, BodyKind::General)
            );
            assert_eq!(kind(1, &[]), (vec![0], 1, BodyKind::Sheet));
            assert_eq!(kind(0, &[]), (Vec::new(), 0, BodyKind::Sheet));
        });
    }
}
