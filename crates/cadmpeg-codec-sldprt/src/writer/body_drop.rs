// SPDX-License-Identifier: Apache-2.0
//! Bodies the B-rep encoder cannot write (§3.4, "Content the target cannot
//! hold"). Where the bodies do not encode together, they are added one group
//! at a time. A group that fails is halved, and its first half is settled
//! before the second is tried. A body that fails alone is not written.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::HashSet;

use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ids::ConfigurationId;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::BodyKind;

use crate::loss::SldprtLossCode;

pub(super) struct Encoded<T> {
    pub(super) partitions: T,
    pub(super) reduced: Option<CadIr>,
    pub(super) losses: Vec<LossNote>,
}

pub(super) fn encode_without_unwritable_bodies<T>(
    ir: &CadIr,
    state: Option<&ConfigurationId>,
    encode: impl Fn(&CadIr) -> Result<T, CodecError>,
) -> Result<Encoded<T>, CodecError> {
    let mut error = match encode(ir) {
        Ok(partitions) => {
            return Ok(Encoded {
                partitions,
                reduced: None,
                losses: Vec::new(),
            })
        }
        Err(error) => bounded(error)?,
    };
    let mut bodies = ir.geometry.bodies.iter().collect::<Vec<_>>();
    let owners = ir.geometry.body_owners();
    let faces = owners.of_faces(&ir.geometry.faces);
    let with_faces = faces.values().copied().collect::<HashSet<_>>();
    // Bodies without a face always encode where no body with a face is beside
    // them, so they come last. A wire body that shares records with another
    // body yields to it.
    bodies.sort_by_key(|body| (!with_faces.contains(&body.id), body.kind == BodyKind::Wire));
    let bodies = bodies.into_iter().map(|body| body.id.clone());
    let bodies = bodies.collect::<Vec<_>>();
    let mut entries = Vec::new();
    let mut encoded = None;
    let owned = subset(ir, &bodies)?;
    if record_count(&owned)? < record_count(ir)? {
        match encode(&owned) {
            Ok(partitions) => {
                entries.push(format!("geometry no body owns ({error})"));
                encoded = Some((partitions, owned));
            }
            Err(left) => error = bounded(left)?,
        }
    }
    if encoded.is_none() {
        if bodies.is_empty() {
            return Err(error);
        }
        let mut kept = Vec::new();
        let mut open = vec![(bodies, Some(error))];
        while let Some((mut group, known)) = open.pop() {
            let error = if let Some(error) = known {
                error
            } else {
                let trial = subset(ir, &[kept.as_slice(), group.as_slice()].concat())?;
                match encode(&trial) {
                    Ok(partitions) => {
                        kept.extend(group);
                        encoded = Some((partitions, trial));
                        continue;
                    }
                    Err(error) => bounded(error)?,
                }
            };
            if let [body] = group.as_slice() {
                entries.push(entry(ir, body, &error.to_string()));
                continue;
            }
            let mid = group
                .len()
                .checked_add(1)
                .map_or(group.len() / 2, |n| n / 2);
            let second = group.split_off(mid);
            open.extend([(second, None), (group, None)]);
        }
    }
    let (partitions, reduced) = match encoded {
        Some(encoded) => encoded,
        None => {
            let empty = subset(ir, &[])?;
            (encode(&empty)?, empty)
        }
    };
    let of = state.map_or_else(String::new, |configuration| {
        format!(" of the state configuration {configuration} stores")
    });
    let losses = vec![SldprtLossCode::WriterBodiesOmitted.note(format!(
        "{} body or bodies{of}, or geometry no body owns, cannot be encoded as SLDPRT B-rep \
         records and are not written: {}",
        entries.len(),
        entries.join("; ")
    ))];
    Ok(Encoded {
        partitions,
        reduced: Some(reduced),
        losses,
    })
}

/// The error of one trial; a resource limit ends the write.
fn bounded(error: CodecError) -> Result<CodecError, CodecError> {
    match error {
        CodecError::ResourceLimit(_) => Err(error),
        error => Ok(error),
    }
}

fn subset(ir: &CadIr, kept: &[BodyId]) -> Result<CadIr, CodecError> {
    let mut subset = super::body_subset(ir, kept)?;
    let kept = kept.iter().collect::<HashSet<_>>();
    subset
        .model
        .tessellations
        .retain(|mesh| mesh.of.body().is_none_or(|body| kept.contains(body)));
    Ok(subset)
}

fn entry(ir: &CadIr, body: &BodyId, reason: &str) -> String {
    let meshes = ir
        .model
        .tessellations
        .iter()
        .filter(|mesh| mesh.of.body() == Some(body))
        .map(|mesh| mesh.id.as_str())
        .collect::<Vec<_>>();
    if meshes.is_empty() {
        format!("{} ({reason})", body.as_str())
    } else {
        format!(
            "{} with tessellation {} ({reason})",
            body.as_str(),
            meshes.join(", ")
        )
    }
}

fn record_count(ir: &CadIr) -> Result<usize, CodecError> {
    let mut count = 0_usize;
    macro_rules! add {
        ($($field:ident $arm:ident),*) => {
            $(
                count = count.checked_add(ir.geometry.$field.len()).ok_or_else(|| {
                    CodecError::Malformed("topology record count overflow".into())
                })?;
            )*
        };
    }
    cadmpeg_ir::topology_arenas!(add);
    Ok(count)
}
