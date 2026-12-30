// SPDX-License-Identifier: Apache-2.0
//! Loss notes that name the records of one exact stream they concern.
//!
//! Each note lists every record it counts, so its text is charged to the
//! retained-byte allowance before it enters the report.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::ids::{BodyId, FaceId, Identity};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::part::{Cause, GivenUpRecord};

use super::model::{
    ExactModel, Face, LeftOutFace, LoopDefect, RecordKind, SurfaceGeometry, UnknownBits,
};
use super::topology::Topology;
use crate::ids::member_scope;
use crate::loss::PvzLossCode;

const RETAIN_RECORD_LIST: &str = "pvz_exact_record_list";

fn charged(ctx: &DecodeContext<'_>, note: LossNote) -> Result<LossNote, CodecError> {
    ctx.retain_bytes(u64_from_index(note.message.len()), RETAIN_RECORD_LIST)?;
    Ok(note)
}

pub(super) fn unknown_bits(
    ctx: &DecodeContext<'_>,
    exact: &ExactModel,
    member: &str,
) -> Result<Option<LossNote>, CodecError> {
    if exact.unknown_bits.is_empty() {
        return Ok(None);
    }
    let records = exact
        .unknown_bits
        .iter()
        .map(describe_bits)
        .collect::<Vec<_>>()
        .join("; ");
    let note = PvzLossCode::ExactHeadBitsUnknown
        .note(format!(
        "geometry member {member:?}: {} exact-stream record heads set bits with no known meaning \
         (PVZ-18, PVZ-19); each record was read under the assumption that the bits were 0: \
         {records}",
        exact.unknown_bits.len()
    ))
        .with_count(u64_from_index(exact.unknown_bits.len()));
    charged(ctx, note).map(Some)
}

pub(super) fn unread_records(
    ctx: &DecodeContext<'_>,
    exact: &ExactModel,
    member: &str,
) -> Result<Vec<LossNote>, CodecError> {
    exact
        .unread
        .iter()
        .map(|record| {
            let (what, cost) = match record.kind {
                RecordKind::Surface | RecordKind::EmbeddedSurface => {
                    ("surface record of", "the face has no surface geometry")
                }
                RecordKind::EdgeCurve => (
                    "record of",
                    "the edges that the record carries have no curve",
                ),
                RecordKind::Pcurve => (
                    "record of",
                    "the coedges that name the record have no pcurve",
                ),
            };
            let loss = GivenUpRecord::new(
                exact_record(member, record.kind, record.index),
                record.cause,
                format_args!(
                    "geometry member {member:?}: the {what} {} {}, of type {}, at offset {} does \
                     not read: {}",
                    record.kind.label(),
                    record.index,
                    record.record_type,
                    record.offset,
                    record.reason
                ),
            )
            .costing(cost)
            .loss()
            .with_entity(exact_record(member, record.kind, record.index).to_string());
            charged(ctx, loss)
        })
        .collect()
}

fn describe_bits(bits: &UnknownBits) -> String {
    let set = [("flags", bits.flags), ("marker", bits.marker)]
        .into_iter()
        .filter(|(_, value)| *value != 0)
        .map(|(field, value)| format!("{field} {value:#04x}"))
        .collect::<Vec<_>>()
        .join(" and ");
    format!(
        "{} {} at offset {} sets {set}",
        bits.kind.label(),
        bits.index,
        bits.offset
    )
}

fn surface_name(geometry: &SurfaceGeometry) -> String {
    let name = match geometry {
        SurfaceGeometry::Plane { .. } => "plane",
        SurfaceGeometry::Cylinder { .. } => "cylinder",
        SurfaceGeometry::Cone { .. } => "cone",
        SurfaceGeometry::Sphere { .. } => "sphere",
        SurfaceGeometry::Torus(_) => "torus",
        SurfaceGeometry::Bspline(_) => "B-spline surface",
        SurfaceGeometry::Undefined { surface_type } => {
            return format!("surface of type {surface_type} with no reading")
        }
    };
    name.to_owned()
}

pub(super) fn unbounded_faces(
    ctx: &DecodeContext<'_>,
    exact: &ExactModel,
    member: &str,
) -> Result<Option<LossNote>, CodecError> {
    let faces: Vec<String> = exact
        .faces
        .iter()
        .enumerate()
        .filter(|(_, face)| face.loops.is_empty() && face.left_out.is_none())
        .map(|(index, face)| {
            let uses = match face.singular_uses.len() {
                0 => String::new(),
                count => format!(" with {count} singular edge uses"),
            };
            format!(
                "face {index}, a {} at offset {}{uses}",
                surface_name(&face.surface.geometry),
                face.offset
            )
        })
        .collect();
    if faces.is_empty() {
        return Ok(None);
    }
    let note = PvzLossCode::ExactFaceUnboundedOmitted
        .note(format!(
        "geometry member {member:?}: {} face records have no loop, bound no region, and were not \
         transferred (PVZ-41): {}",
        faces.len(),
        faces.join("; ")
    ))
        .with_count(u64_from_index(faces.len()));
    charged(ctx, note).map(Some)
}

/// How often the kept loops use each written edge: 0, 1, or 2 for any more.
fn kept_uses(exact: &ExactModel, topology: &Topology) -> Vec<usize> {
    let mut uses = vec![0_usize; exact.edges.len()];
    let coedges = exact.loops.iter().flat_map(|record| &record.coedges);
    for edge in coedges.filter_map(|coedge| coedge.edge) {
        if let Some(count) = uses.get_mut(topology.written_edge(edge).0) {
            *count = if *count == 0 { 1 } else { 2 };
        }
    }
    uses
}

fn consequence(
    left_out: &LeftOutFace,
    written: Option<(&[usize], &Topology)>,
    open: Option<&BodyId>,
) -> String {
    let Some((uses, topology)) = written else {
        return "no other face of the member has a loop, so the member has no exact body"
            .to_owned();
    };
    let edges: std::collections::BTreeSet<usize> = left_out
        .edges
        .iter()
        .map(|edge| topology.written_edge(*edge).0)
        .filter(|edge| !topology.singular_edges.contains(edge) && uses.get(*edge) == Some(&1))
        .collect();
    match (edges.len(), open) {
        (0, None) => "the other faces of the member form closed shells".to_owned(),
        (0, Some(body)) => format!(
            "no other face names the edge records of the face; body {body} holds the open shells of the \
             member"
        ),
        (count, Some(body)) => format!(
            "{count} edges of the face now bound one face each, so body {body} is open where the \
             face is missing"
        ),
        (count, None) => format!("{count} edges of the face now bound one face each"),
    }
}

pub(super) fn left_out_faces(
    ctx: &DecodeContext<'_>,
    exact: &ExactModel,
    member: &str,
    topology: Option<&Topology>,
    open: Option<&BodyId>,
    face_id: impl Fn(usize) -> FaceId,
) -> Result<Vec<LossNote>, CodecError> {
    let left_out: Vec<(usize, &Face, &LeftOutFace)> = exact
        .faces
        .iter()
        .enumerate()
        .filter_map(|(index, face)| Some((index, face, face.left_out.as_ref()?)))
        .collect();
    if left_out.is_empty() {
        return Ok(Vec::new());
    }
    let uses = topology.map(|topology| kept_uses(exact, topology));
    let written = uses.as_deref().zip(topology);
    left_out
        .into_iter()
        .map(|(index, face, left_out)| {
            let reason = match left_out.reason {
                LoopDefect::Marker(marker) => {
                    format!("has the undefined marker {marker} (PVZ-21)")
                }
                LoopDefect::NoCoedge => "has no coedge".to_owned(),
            };
            let loss = GivenUpRecord::new(
                face_id(index),
                Cause::Undecoded,
                format_args!(
                    "geometry member {member:?}: the loop at offset {} of face {index}, a {}, \
                     {reason}, so the face is missing",
                    left_out.offset,
                    surface_name(&face.surface.geometry)
                ),
            )
            .costing(consequence(left_out, written, open))
            .loss()
            .with_entity(face_id(index).to_string());
            charged(ctx, loss)
        })
        .collect()
}

fn exact_record(member: &str, kind: RecordKind, index: usize) -> Identity {
    let namespace = match kind {
        RecordKind::Surface | RecordKind::EmbeddedSurface => {
            cadmpeg_ir::identity_namespace!("pvz", "model", "exact-surface-record")
        }
        RecordKind::EdgeCurve => {
            cadmpeg_ir::identity_namespace!("pvz", "model", "exact-edge-record")
        }
        RecordKind::Pcurve => {
            cadmpeg_ir::identity_namespace!("pvz", "model", "exact-pcurve-record")
        }
    };
    Identity::compose(&namespace, member_scope(member).colon(index))
}
