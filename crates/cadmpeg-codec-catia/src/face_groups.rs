// SPDX-License-Identifier: Apache-2.0
//! Faces that shared edges join, and the body kind that the closed groups give.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::HashMap;
use std::hash::Hash;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::disjoint_set;
use cadmpeg_ir::topology::BodyKind;

pub(crate) struct FaceGroups {
    pub(crate) labels: Vec<usize>,
    pub(crate) count: usize,
    pub(crate) kind: BodyKind,
}

/// `whole` is indexed by face. A face past its end is not whole, so an empty
/// slice leaves an edgeless body a sheet.
pub(crate) fn face_groups<E: Copy + Eq + Hash>(
    ctx: &DecodeContext<'_>,
    face_count: usize,
    uses: &[(usize, E)],
    whole: &[bool],
) -> Result<FaceGroups, CodecError> {
    let labels = disjoint_set::labels(face_count, uses.iter().copied());
    let count = match labels.iter().max() {
        Some(&label) => label
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("CATIA face group count overflow"))?,
        None => 0_usize,
    };
    let mut edges = HashMap::<E, (usize, usize)>::new();
    for &(face, edge) in uses {
        let entry: &mut (usize, usize) = edges.entry(edge).or_insert((labels[face], 0_usize));
        entry.1 = entry
            .1
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("CATIA face group edge-use count overflow"))?;
    }
    let mut groups = ctx.alloc_filled(count, (false, true), "catia_face_group_closure")?;
    let mut branched = false;
    for &(group, uses) in edges.values() {
        groups[group].0 = true;
        groups[group].1 &= uses == 2;
        branched |= uses > 2;
    }
    for (face, &group) in labels.iter().enumerate() {
        if !groups[group].0 && !whole.get(face).copied().unwrap_or(false) {
            groups[group].1 = false;
        }
    }
    let closed = groups.iter().filter(|(_, closed)| *closed).count();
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
            let kind = |faces, uses: &[(usize, u32)], whole: &[bool]| {
                let groups = face_groups(ctx, faces, uses, whole).expect("face groups");
                (groups.labels, groups.count, groups.kind)
            };
            assert_eq!(
                kind(3, &[(2, 7), (0, 8), (2, 8), (1, 9)], &[]),
                (vec![0, 1, 0], 2, BodyKind::Sheet)
            );
            assert_eq!(
                kind(2, &[(0, 1), (1, 1), (0, 2), (1, 2)], &[]),
                (vec![0, 0], 1, BodyKind::Solid)
            );
            assert_eq!(
                kind(2, &[(0, 1), (0, 1), (1, 2)], &[]),
                (vec![0, 1], 2, BodyKind::General)
            );
            assert_eq!(
                kind(1, &[(0, 1), (0, 1), (0, 1)], &[]),
                (vec![0], 1, BodyKind::General)
            );
            assert_eq!(kind(1, &[], &[]), (vec![0], 1, BodyKind::Sheet));
            assert_eq!(kind(1, &[], &[true]), (vec![0], 1, BodyKind::Solid));
            assert_eq!(kind(0, &[], &[]), (Vec::new(), 0, BodyKind::Sheet));
        });
    }
}
