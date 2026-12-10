// SPDX-License-Identifier: Apache-2.0
//! Admission of an unwalked boundary-dummy FIN, and of a vertexless ring
//! EDGE, to the face loop that bounds it.

use super::{topology, EdgeIncidence, WalkedFace};

/// Whether one FIN record is a sheet-boundary dummy: its loop and sibling
/// links are all null sentinels, so it never walks in a face loop.
fn is_boundary_dummy(fin: &topology::Coedge) -> bool {
    fin.refs[1] <= 1 && fin.refs[2] <= 1 && fin.refs[3] <= 1
}

/// The outcome of sheet-boundary dummy-partner recovery for one edge whose
/// canonical FIN has no walked incidence.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum DummyRecovery {
    /// The partner corroborates both endpoints in ring order: start, end,
    /// and the walked partner incidence.
    Admitted(u32, u32, EdgeIncidence),
    /// A dummy-partner candidate fails corroboration and is withheld.
    Withheld,
    /// No dummy-partner candidate exists; the edge stays silently dropped.
    Absent,
}

pub(super) fn recover_dummy_partner_edge(
    edge_attr: u32,
    canonical: u32,
    incidences: &[EdgeIncidence],
    t: &topology::Tables,
) -> DummyRecovery {
    let Some(fin) = t.coedges().get(&canonical) else {
        return DummyRecovery::Absent;
    };
    if !is_boundary_dummy(fin) || fin.refs[6] != edge_attr {
        return DummyRecovery::Absent;
    }
    let partner_attr = fin.refs[5];
    if partner_attr <= 1 || partner_attr == canonical {
        return DummyRecovery::Absent;
    }
    let Some(partner) = t.coedges().get(&partner_attr) else {
        return DummyRecovery::Absent;
    };
    if partner.refs[5] != canonical || partner.refs[6] != edge_attr {
        return DummyRecovery::Absent;
    }
    let Some(incidence) = incidences
        .iter()
        .find(|incidence| incidence.fin == partner_attr)
    else {
        return DummyRecovery::Absent;
    };
    let ring_vuse = incidence.ring_vuse;
    if fin.refs[4] <= 1 && partner.refs[4] <= 1 && ring_vuse <= 1 {
        let (start, end) = incidence.ends(fin.refs[4], partner.refs[4]);
        return DummyRecovery::Admitted(start, end, *incidence);
    }
    let forward_linked = incidence.forward_linked;
    let dummy_stored = fin.refs[4] > 1;
    let dummy_vuse = fin_vertex_use(canonical, fin.refs[4], t);
    // A vertex fin ring names the FINs that end at the VERTEX, so it can
    // stand in only for a pointer that the slot role reads as an end: the
    // pointer of a FIN in a forward-linked loop.
    let partner_vuse = if partner.refs[4] > 1 || !forward_linked {
        partner.refs[4]
    } else {
        fin_vertex_use(partner_attr, partner.refs[4], t)
    };
    let corroborated = dummy_vuse > 1
        && partner_vuse > 1
        && if dummy_stored {
            // The fin ring names the FINs that end at a VERTEX, and a stored
            // pointer is the dummy's end only in a forward-linked loop.
            dummy_vuse == ring_vuse
                || (ring_vuse <= 1
                    && forward_linked
                    && vertex_fin_ring_names(dummy_vuse, canonical, t))
        } else {
            // The vertex that names the dummy is the dummy's end, which is
            // the partner's start: the ring order supplies it in a
            // forward-linked loop, and the partner's own pointer otherwise.
            let expected = if forward_linked {
                ring_vuse
            } else {
                incidence.own_vuse
            };
            dummy_vuse == expected || (ring_vuse <= 1 && forward_linked)
        };
    // The dummy's slot value, read as the partner's loop reads a FIN: its
    // end in a forward-linked loop and its start otherwise. The start of
    // the dummy is the partner's end, which only the ring order supplies.
    let dummy_own = if dummy_stored || forward_linked {
        dummy_vuse
    } else {
        ring_vuse
    };
    if !corroborated || dummy_own <= 1 {
        return DummyRecovery::Withheld;
    }
    let (start, end) = incidence.ends(dummy_own, partner_vuse);
    DummyRecovery::Admitted(start, end, *incidence)
}

/// The vertex-use at which FIN `fin_attr` ends. A stored `vertex` pointer
/// is authoritative. For a null pointer, the unique VERTEX whose fin ring
/// names the FIN supplies it; otherwise the result stays null.
fn fin_vertex_use(fin_attr: u32, stored: u32, t: &topology::Tables) -> u32 {
    if stored > 1 {
        return stored;
    }
    let mut naming = t
        .vertex_uses()
        .keys()
        .filter(|&&vuse| vertex_fin_ring_names(vuse, fin_attr, t));
    match (naming.next(), naming.next()) {
        (Some(&vuse), None) => vuse,
        _ => stored,
    }
}

/// Whether the fin ring of VERTEX `vuse` names FIN `fin_attr`: the ring
/// starts at the VERTEX FIN pointer and follows each FIN's `next_at_vx`.
fn vertex_fin_ring_names(vuse: u32, fin_attr: u32, t: &topology::Tables) -> bool {
    let first = t
        .vertex_uses()
        .get(&vuse)
        .map_or(0, |vertex| vertex.refs[1]);
    let mut at = first;
    for _ in 0..=t.coedges().len() {
        if at <= 1 || at == fin_attr {
            return at == fin_attr;
        }
        at = t.coedges().get(&at).map_or(0, |fin| fin.refs[8]);
        if at == first {
            return false;
        }
    }
    false
}

pub(super) fn admit_vertexless_ring_edge(
    [edge_attr, fin_attr, curve_attr]: [u32; 3],
    closes: bool,
    faces: &[WalkedFace],
    t: &topology::Tables,
) -> bool {
    let Some(fin) = t.coedges().get(&fin_attr) else {
        return false;
    };
    if fin.refs[6] != edge_attr || fin.refs[4] > 1 {
        return false;
    }
    let partner_attr = fin.refs[5];
    if partner_attr <= 1 || partner_attr == fin_attr {
        return false;
    }
    let Some(partner) = t.coedges().get(&partner_attr) else {
        return false;
    };
    if partner.refs[5] != fin_attr
        || partner.refs[6] != edge_attr
        || partner.refs[4] > 1
        || partner.sense == fin.sense
    {
        return false;
    }
    if !closes || curve_attr <= 1 {
        return false;
    }
    let mut single = false;
    for face in faces {
        for (loop_attr, ring) in &face.loops {
            if ring.len() == 1 && ring[0] == fin_attr {
                single = t
                    .loops()
                    .get(loop_attr)
                    .is_some_and(|lp| t.bridges().contains_key(&lp.refs[2]));
            }
        }
    }
    if !single {
        return false;
    }
    let partner_single_or_dummy = is_boundary_dummy(partner)
        || faces
            .iter()
            .flat_map(|face| &face.loops)
            .any(|(_, ring)| ring.len() == 1 && ring[0] == partner_attr);
    if !partner_single_or_dummy {
        return false;
    }
    let dummies = t
        .coedges()
        .values()
        .filter(|ce| ce.refs[6] == edge_attr && is_boundary_dummy(ce))
        .count();
    dummies <= 1
}
