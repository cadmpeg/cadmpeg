// SPDX-License-Identifier: Apache-2.0
//! Sketch curves that are projections of an element of another document
//! (`docs/formats/solidedge.md` §5.5).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::names::NativeName;
use cadmpeg_ir::design::ops::sketch::{Derivation, DerivationMode};
use cadmpeg_ir::design::selection::{Anchor, OrderedSelection, PickTarget, Picked};

use super::super::{MemberOutcome, RelationCtx};
use super::projection::{has_projected_source_kind, has_zero_distance};
use super::{is_circular, is_line};
use crate::psm::Object;

const EXTERNAL_CLASS: &str = "CLSID_JExtRefObject";

/// What the source identifier of a pair names.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Source {
    External,
    Absent,
    /// A sketch curve, a proxy, an object of another class or no object.
    Other,
}

fn source_of(rctx: &RelationCtx<'_, '_>, id: u32) -> Source {
    if id == 0 || rctx.sketch.curves.contains_key(&id) {
        Source::Other
    } else if rctx.cluster.object(id).is_none() {
        Source::Absent
    } else if rctx
        .cluster
        .object_of_class(rctx.types, id, EXTERNAL_CLASS)
        .is_some()
    {
        Source::External
    } else {
        Source::Other
    }
}

/// Whether the record is a projection from external objects, or why it is not.
/// `None` for a record without an external source.
fn admit(
    rctx: &RelationCtx<'_, '_>,
    bytes: &[u8],
    raw_pairs: &[(u32, u32)],
) -> Option<Result<(), &'static str>> {
    let sources: Vec<_> = raw_pairs
        .iter()
        .map(|&(source, _)| source_of(rctx, source))
        .collect();
    let projected = has_projected_source_kind(bytes);
    if !sources.contains(&Source::External) {
        return (projected && sources.iter().all(|&source| source == Source::Absent))
            .then_some(Err("absent external source or proxy object"));
    }
    Some(if sources.contains(&Source::Absent) {
        Err("absent external source object")
    } else if sources.contains(&Source::Other) {
        Err("external source mixed with another source")
    } else if !projected {
        Err("external source with another source kind")
    } else if !has_zero_distance(bytes) {
        Err("external source with a distance other than zero")
    } else {
        Ok(())
    })
}

/// The element of another document that the external object `id` stands for.
fn external_element(id: u32) -> Result<OrderedSelection, CodecError> {
    let name = NonBlankString::new(format!("{EXTERNAL_CLASS} {id}"))
        .ok_or_else(|| CodecError::malformed("external source name is blank"))?;
    Ok(OrderedSelection::one(
        Anchor::Input,
        Picked {
            native: Some(NativeName::text(cadmpeg_ir::codec_id!("solidedge"), name)),
            ..Picked::new(PickTarget::Native { within: None })
        },
    ))
}

/// States each result curve of a `CLSID_JOffsetCns2d` record with external
/// sources as a projection. `None` for a record without an external source.
pub(super) fn project_offset(
    rctx: &mut RelationCtx<'_, '_>,
    object: &Object<'_>,
    raw_pairs: &[(u32, u32)],
) -> Result<Option<MemberOutcome>, CodecError> {
    match admit(rctx, object.bytes, raw_pairs) {
        None => return Ok(None),
        Some(Err(reason)) => return Ok(Some(MemberOutcome::Unread(reason))),
        Some(Ok(())) => {}
    }
    let sketch = rctx.sketch;
    let mut derived = Vec::new();
    for &(source, result) in raw_pairs {
        let Some((id, curve)) = sketch.curves.get(&result) else {
            return Ok(Some(MemberOutcome::Unread(
                "external source of a curve that is not in the sketch",
            )));
        };
        if !is_line(curve) && !is_circular(curve) {
            return Ok(Some(MemberOutcome::Unread(
                "external source of an unsupported curve type",
            )));
        }
        if rctx.out.derived.contains_key(id) {
            return Ok(Some(MemberOutcome::Unread("conflicting derived operand")));
        }
        let derivation = Derivation::new(DerivationMode::Project, external_element(source)?);
        derived.push((id.clone(), derivation));
    }
    rctx.out.external_projections = rctx
        .out
        .external_projections
        .checked_add(derived.len())
        .ok_or_else(|| CodecError::malformed("external projection count overflows"))?;
    rctx.out.derived.extend(derived);
    Ok(Some(MemberOutcome::Emitted))
}
