// SPDX-License-Identifier: Apache-2.0
//! The FIN links of a loop ring and the curves a tolerant edge reads from its
//! FINs.

use std::collections::HashMap;

use super::topology;

/// Whether every FIN of a ring carries a forward link.
pub(super) fn ring_forward_linked(ring: &[u32], t: &topology::Tables) -> bool {
    ring.iter()
        .all(|ce_attr| t.coedges().get(ce_attr).is_some_and(|ce| ce.refs[2] > 1))
}

/// Whether every walked FIN's forward link is reciprocal when present.
///
/// A null forward link carries no claim. A present one must name a FIN of
/// the same loop whose backward link returns.
pub(super) fn ring_forward_reciprocal(ring: &[u32], loop_ref: u32, t: &topology::Tables) -> bool {
    ring.iter().all(|ce_attr| {
        let Some(forward) = t.coedges().get(ce_attr).map(|ce| ce.refs[2]) else {
            return false;
        };
        if forward <= 1 {
            return true;
        }
        t.coedges()
            .get(&forward)
            .is_some_and(|next| next.refs[1] == loop_ref && next.refs[3] == *ce_attr)
    })
}

/// The fin curve (`refs[7]`) a tolerant edge reads its geometry from (spec
/// §7.6): the canonical fin's, else its partner's, a `decoded` one first.
pub(super) fn tolerant_edge_curve(
    canonical: u32,
    coedges: &HashMap<u32, topology::Coedge>,
    decoded: impl Fn(u32) -> bool,
) -> Option<u32> {
    let fin = coedges.get(&canonical)?;
    let partner = coedges
        .get(&fin.refs[5])
        .filter(|partner| partner.refs[6] == fin.refs[6]);
    let curves = [Some(fin), partner]
        .into_iter()
        .flatten()
        .map(|fin| fin.refs[7])
        .filter(|curve| *curve > 1)
        .collect::<Vec<_>>();
    curves
        .iter()
        .copied()
        .find(|curve| decoded(*curve))
        .or_else(|| curves.first().copied())
}

/// [`tolerant_edge_curve`], taking a curve on a surface carrier first.
pub(super) fn tolerant_fin_curve(
    canonical: u32,
    coedges: &HashMap<u32, topology::Coedge>,
    stated: impl Fn(u32) -> bool,
    decodes: impl Fn(u32) -> bool,
) -> Option<u32> {
    tolerant_edge_curve(canonical, coedges, &stated)
        .filter(|curve| stated(*curve))
        .or_else(|| tolerant_edge_curve(canonical, coedges, decodes))
}
