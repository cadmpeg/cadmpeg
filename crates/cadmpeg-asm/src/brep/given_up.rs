// SPDX-License-Identifier: Apache-2.0
//! The topology records a model decode reads and leaves out of the B-rep.
//!
//! A record the walk reaches but whose emit pass finds a reference it cannot
//! state, a face that no shell owns, and a face whose surface reference
//! resolves to no record, are withheld; the embedding codec gives each one up
//! as a part over its own framed bytes (CADIR §3.3). Each part's dropped list
//! names the neutral id the record would carry, so the decode wrapper drops or
//! marks every record that references it, and, for a face, its surface and the
//! records its loops reach that never reached the B-rep. The shell of a
//! withheld face states unstated members, and the face's part lists it as
//! marked.

use super::dense::{
    IdCache, ReachableBits, RecordKind, RecordTableView, R_COEDGE, R_COEDGE_OWNER_MISMATCH, R_EDGE,
    R_EMITTED_ENTITY, R_LOOP, R_POINT, R_VERTEX,
};
use crate::fast_hash::{FastMap, FastSet};

use cadmpeg_core::decode::{u64_from_index, ArenaClass, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::ids::{Identity, ShellId};
use cadmpeg_ir::topology::Unstated;
use cadmpeg_ir::unknown::part::{Cause, Part};

use super::attributes::unknown_record_id;
use super::entity::{RecordGraph, TableGraph};
use super::geometry::{coedge_pcurve_ref, collect_carrier, vertex_point_ref};
use super::AsmBrep;
use crate::ids::IdFormat;
use crate::sab::Record;

const FACE_ON_NO_SHELL: &str =
    "standalone source face has no shell owner required by the IR; face omitted";

/// A topology record the model decode read and left out of the B-rep: the
/// embedding codec gives it up as a part over its bytes (CADIR §3.3), in the
/// stream that holds the ASM bytes, keeping only a digest where a record it
/// retains already holds the whole stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WithheldRecord {
    /// The part kind: the record's topology kind.
    pub kind: &'static str,
    /// The record's offset in the decoded ASM bytes.
    pub offset: usize,
    /// The record's bytes, from `offset`.
    pub bytes: Vec<u8>,
    /// The give-up's cause: [`Cause::Unreadable`] where the record breaks
    /// the topology rules of the format, [`Cause::Undecoded`] where it needs
    /// a record the decode does not state.
    pub cause: Cause,
    /// Why the decode leaves the record out.
    pub reason: &'static str,
    /// The neutral id the record would carry, then the ids of the records
    /// that need it and never reached the B-rep.
    pub dropped: Vec<Identity>,
    /// The emitted records that state unstated members because the record
    /// is left out: the shell of a face.
    pub marked: Vec<Identity>,
}

impl WithheldRecord {
    /// The part of `codec` over this record's bytes, naming the records it
    /// drops and marks.
    #[must_use]
    pub fn part(&self, codec: &'static str) -> Part<'_> {
        Part::at(
            codec,
            self.kind,
            u64_from_index(self.offset),
            &self.bytes,
            [ArenaClass::Model],
        )
        .dropping(self.dropped.iter().cloned())
        .marking(self.marked.iter().cloned())
    }

    /// Whether the record is a face that no shell owns. Such a face belongs to
    /// no body, so every body of the stream is complete without it.
    #[must_use]
    pub fn is_face_on_no_shell(&self) -> bool {
        self.reason == FACE_ON_NO_SHELL
    }

    /// The error the part's give-up states.
    #[must_use]
    pub fn error(&self) -> CodecError {
        CodecError::malformed(self.reason)
    }
}

#[derive(Clone, Copy)]
pub(super) struct WithheldDenseInputs<'a> {
    pub(super) source: Option<(&'a [u8], bool)>,
    pub(super) view: &'a RecordTableView,
    pub(super) subshell_shells: &'a FastMap<i64, i64>,
    pub(super) reach: &'a ReachableBits,
    pub(super) format: IdFormat,
}

pub(super) fn list_withheld_dense(
    ctx: &DecodeContext<'_>,
    out: &mut AsmBrep,
    records: &[impl AsRef<Record>],
    inputs: WithheldDenseInputs<'_>,
    id_cache: &mut IdCache,
) -> Result<(), CodecError> {
    const CANDIDATE_MASK: u32 =
        R_LOOP | R_COEDGE | R_COEDGE_OWNER_MISMATCH | R_EDGE | R_VERTEX | R_POINT;
    let WithheldDenseInputs {
        source,
        view,
        subshell_shells,
        reach,
        format,
    } = inputs;
    let bytes = source.map(|(bytes, _)| bytes);
    let keep = source.is_some_and(|(_, keep)| keep);
    let graph = TableGraph {
        records,
        view,
        reach,
    };
    let mut withheld = Vec::new();
    for (pos, raw) in records.iter().enumerate() {
        let canon = view.canon_pos(pos);
        let bits = reach.bits(canon);
        if (bits & R_EMITTED_ENTITY) != 0 {
            continue;
        }
        let kind = view.kinds[pos];
        if (bits & CANDIDATE_MASK) == 0
            && !matches!(kind, RecordKind::Face | RecordKind::RegionOrLump)
        {
            continue;
        }
        let r = raw.as_ref();
        let index = view.indices[pos];
        if let Some((withheld_kind, cause, reason)) = withheld_cause(&graph, index, kind, r) {
            let own = id_cache.for_pos(canon, index);
            withheld.push((index, r, withheld_kind, cause, reason, own));
        }
    }
    if withheld.is_empty() {
        return Ok(());
    }
    let mut named = FastSet::default();
    let mut retained = FastSet::default();
    if bytes.is_some() {
        named.extend(withheld.iter().map(|(.., own)| own.as_str().to_owned()));
        retained.extend(out.unknowns.iter().map(|record| record.id().as_str()));
    }
    let mut shell_positions = None;
    for (face, r, kind, cause, reason, own) in withheld {
        let mut marked = None;
        if let ("face", Some(owner)) = (kind, r.ref_at(5)) {
            let shell_idx = subshell_shells.get(&owner).copied().unwrap_or(owner);
            let shell = id_cache.for_index(&view.lookup, shell_idx);
            let shell_id = ShellId::from(shell.clone());
            let positions = shell_positions.get_or_insert_with(|| {
                let mut positions = crate::fast_hash::FastMap::default();
                for (index, record) in out.shells.iter().enumerate() {
                    positions.entry(record.id.clone()).or_insert(index);
                }
                positions
            });
            if let Some(&index) = positions.get(&shell_id) {
                out.shells[index].unstated = Some(Unstated::Members);
                marked = Some(shell);
            }
        }
        let Some(bytes) = bytes else {
            continue;
        };
        let mut dropped = vec![own];
        if kind == "face" {
            for (index, child) in face_children(&graph, face, r) {
                if graph.has_reach(index, R_EMITTED_ENTITY)
                    || retained.contains(unknown_record_id(child, format)?.as_str())
                {
                    continue;
                }
                let child_id = id_cache.for_index(&view.lookup, index);
                if named.insert(child_id.as_str().to_owned()) {
                    dropped.push(child_id);
                }
            }
        }
        let span = r.bytes_in(bytes)?;
        if !keep {
            continue;
        }
        let mut record_bytes = ctx.alloc_filled(span.len(), 0_u8, "withheld ASM record bytes")?;
        record_bytes.copy_from_slice(span);
        out.withheld.push(WithheldRecord {
            kind,
            offset: r.offset,
            bytes: record_bytes,
            cause,
            reason,
            dropped,
            marked: marked.into_iter().collect(),
        });
    }
    Ok(())
}

/// Why a record that the decode read is not in the model: the kind of the
/// record, the cause and the reason. `None` for a record that the model does
/// not miss.
pub(super) fn withheld_cause(
    graph: &impl RecordGraph,
    index: i64,
    kind: RecordKind,
    r: &Record,
) -> Option<(&'static str, Cause, &'static str)> {
    use Cause::{Undecoded, Unreadable};
    match kind {
        RecordKind::Face if r.ref_at(5).is_none() => Some(("face", Undecoded, FACE_ON_NO_SHELL)),
        RecordKind::Face => match r.ref_at(7) {
            None => Some(("face", Unreadable, "the face record states no surface")),
            Some(surface) if graph.record(surface).is_none() => Some((
                "face",
                Unreadable,
                "the face record's surface reference names no record",
            )),
            Some(_) => None,
        },
        RecordKind::Loop if graph.has_reach(index, R_LOOP) => Some(if r.ref_at(5).is_none() {
            ("loop", Unreadable, "the loop record names no face")
        } else {
            (
                "loop",
                Undecoded,
                "the loop record's coedge ring holds no coedge the loop owns",
            )
        }),
        _ if kind.is_coedge()
            && graph.has_reach(index, R_COEDGE_OWNER_MISMATCH)
            && !graph.has_reach(index, R_COEDGE) =>
        {
            Some((
                "coedge",
                if r.ref_at(8).is_some_and(|at| graph.record(at).is_some()) {
                    Undecoded
                } else {
                    Unreadable
                },
                "the coedge record's loop is no loop of a kept face",
            ))
        }
        _ if kind.is_coedge() && graph.has_reach(index, R_COEDGE) => {
            let held = |slot: usize, flag: u32| r.ref_at(slot).map(|at| graph.has_reach(at, flag));
            let (cause, reason) = match (
                held(3, R_COEDGE),
                held(4, R_COEDGE),
                held(6, R_EDGE),
                held(8, R_LOOP),
            ) {
                (None, ..) => (Unreadable, "the coedge record states no next coedge"),
                (_, None, ..) => (Unreadable, "the coedge record states no previous coedge"),
                (_, _, None, _) => (Unreadable, "the coedge record states no edge"),
                (.., None) => (Unreadable, "the coedge record names no loop"),
                (Some(false), ..) => (
                    Unreadable,
                    "the coedge record's next coedge is no coedge of its ring",
                ),
                (_, Some(false), ..) => (
                    Unreadable,
                    "the coedge record's previous coedge is no coedge of its ring",
                ),
                (_, _, Some(false), _) => (
                    Unreadable,
                    "the coedge record's edge reference names no edge record",
                ),
                (.., Some(false)) => (
                    if r.ref_at(8).is_some_and(|at| graph.record(at).is_some()) {
                        Undecoded
                    } else {
                        Unreadable
                    },
                    "the coedge record's loop is no loop of a kept face",
                ),
                _ => (
                    Undecoded,
                    "the coedge record names a reference the decode does not hold",
                ),
            };
            Some(("coedge", cause, reason))
        }
        _ if kind.is_edge() && graph.has_reach(index, R_EDGE) => Some((
            "edge",
            Unreadable,
            if r.ref_at(3).is_none() || r.ref_at(5).is_none() {
                "the edge record states no start or end vertex"
            } else {
                "the edge record's vertex reference names no vertex record"
            },
        )),
        _ if kind.is_vertex() && graph.has_reach(index, R_VERTEX) => {
            Some(match vertex_point_ref(r) {
                None => ("vertex", Unreadable, "the vertex record states no point"),
                Some(_) => (
                    "vertex",
                    Undecoded,
                    "the vertex record's point reference names no point the decode holds",
                ),
            })
        }
        RecordKind::Point
            if graph.has_reach(index, R_POINT) && collect_carrier(r).first_position().is_none() =>
        {
            Some(("point", Unreadable, "the point record states no position"))
        }
        RecordKind::RegionOrLump if r.ref_at(5).is_none() => {
            Some(("region", Unreadable, "the region record names no body"))
        }
        _ => None,
    }
}

/// The records that belong to a face, in the order that the loops of the face
/// reach them.
pub(super) fn face_children<'g>(
    graph: &'g impl RecordGraph,
    face_index: i64,
    face: &Record,
) -> Vec<(i64, &'g Record)> {
    let mut children = FaceChildren {
        graph,
        reached: Vec::new(),
        seen: FastSet::default(),
    };
    children.reach(face.ref_at(7), |k| {
        k.is_analytic_surface() || k == RecordKind::Spline
    });
    let Ok(()) = super::topology::walk_face_coedges::<std::convert::Infallible>(
        face_index,
        face,
        |idx| graph.record(idx),
        |idx| graph.kind(idx),
        |entry| match entry {
            super::topology::FaceLink::Loop(loop_index, lp) => {
                Ok(children.first_reach(loop_index, lp))
            }
            super::topology::FaceLink::MismatchedCoedge(..) => Ok(false),
            super::topology::FaceLink::Coedge(coedge_index, coedge) => {
                if !children.first_reach(coedge_index, coedge) {
                    return Ok(false);
                }
                children.reach(coedge_pcurve_ref(coedge), |k| k == RecordKind::Pcurve);
                if let Some(edge) = children.reach(coedge.ref_at(6), RecordKind::is_edge) {
                    children.reach(edge.ref_at(8), |k| {
                        k.is_analytic_curve() || k == RecordKind::Intcurve
                    });
                    for slot in [3, 5] {
                        if let Some(vertex) =
                            children.reach(edge.ref_at(slot), RecordKind::is_vertex)
                        {
                            children.reach(vertex_point_ref(vertex), |k| k == RecordKind::Point);
                        }
                    }
                }
                Ok(true)
            }
        },
    );
    children.reached
}

struct FaceChildren<'g, G> {
    graph: &'g G,
    reached: Vec<(i64, &'g Record)>,
    seen: FastSet<i64>,
}

impl<'g, G: RecordGraph> FaceChildren<'g, G> {
    fn owned(&self, index: i64, kind_ok: fn(RecordKind) -> bool) -> Option<&'g Record> {
        let graph = self.graph;
        graph.kind(index).filter(|&kind| kind_ok(kind))?;
        graph.record(index)
    }

    fn first_reach(&mut self, index: i64, record: &'g Record) -> bool {
        let first = self.seen.insert(index);
        if first {
            self.reached.push((index, record));
        }
        first
    }

    fn reach(&mut self, index: Option<i64>, kind_ok: fn(RecordKind) -> bool) -> Option<&'g Record> {
        let index = index?;
        let record = self.owned(index, kind_ok)?;
        self.first_reach(index, record);
        Some(record)
    }
}

#[cfg(test)]
mod tests;
