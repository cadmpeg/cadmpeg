// SPDX-License-Identifier: Apache-2.0
//! The HOOPS Stream Format model body.
//!
//! [`decode_body`] walks the inflated model stream with exact record length
//! rules ([`walk`]), collects library bodies, tree nodes, and the object store
//! ([`tree`]), extracts structural nodes, library bodies, and display states
//! ([`structure`]), decodes shells into meshes ([`shape`]), and emits bodies,
//! product definitions, and occurrences ([`emit`]). The stream stores display
//! meshes only, so every body is a faceted B-rep.

mod annotations;
mod appearance;
mod drawings;
mod emit;
mod mesh_decode;
mod shape;
mod structure;
mod tree;
mod walk;

pub(crate) use annotations::apply_package_extras;
pub(crate) use walk::is_known_opcode;

use std::collections::BTreeSet;

use cadmpeg_core::decode::{u64_from_index, ArenaClass, DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::part::{Cause, DecodeParts, GivenUpPart, Part};

use crate::dialect::Grammar;
use crate::loss::EdrawingsLossCode;
use structure::Structure;
use tree::{ClaimedSide, Object, SegmentTree, Span};

/// Part kind of an object record of the store.
const OBJECT_PART: &str = "model-object";
/// Part kind of a tree node segment.
const NODE_PART: &str = "tree-node";
/// Part kind of the unread tail after a mid-stream stop.
const TAIL_PART: &str = "model-stream-tail";

/// Gives up the record or segment at `span` of the model stream.
fn give_up_span(
    ctx: &DecodeContext<'_>,
    tree: &SegmentTree<'_>,
    kind: &'static str,
    span: Span,
    cause: Cause,
    error: CodecError,
) -> Result<GivenUpPart, CodecError> {
    let bytes = tree
        .stream
        .get(span.start..span.end)
        .ok_or_else(|| CodecError::malformed("a record lies outside the model stream"))?;
    let part = Part::at(
        "edrawings",
        kind,
        u64_from_index(span.start),
        bytes,
        [ArenaClass::Model],
    )
    .in_stream(cadmpeg_ir::stream_name!("eModel"));
    ctx.give_up_part(part, cause, error)
}

/// Inputs for decoding one inflated model stream.
#[derive(Clone, Copy)]
pub(crate) struct ModelInput<'a> {
    pub(crate) body: View<'a>,
    pub(crate) materials_xml: Option<View<'a>>,
    pub(crate) parsed_header: Option<&'a crate::header::ApplicationHeader>,
    pub(crate) grammar: Grammar,
}

/// Decodes the inflated model stream in `input` into `ir`. Returns whether any
/// geometry was transferred, or the cause and the record rule that stopped
/// the walk, for the caller to give the model member up. Entities are
/// charged through `ctx`, and the records that are not transferred go to
/// `given_up`.
pub(crate) fn decode_body(
    ctx: &DecodeContext<'_>,
    input: ModelInput<'_>,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
    given_up: &mut Vec<GivenUpPart>,
) -> Result<Result<bool, (Cause, CodecError)>, CodecError> {
    let ModelInput {
        body,
        materials_xml,
        parsed_header,
        grammar,
    } = input;
    let tree = SegmentTree::collect(ctx, body, grammar)?;
    let header_configuration = parsed_header.and_then(|header| header.configuration.as_deref());
    let header_build = parsed_header.and_then(|header| header.build.as_deref());
    let structure =
        Structure::from_tree_with_header(ctx, &tree, header_configuration, header_build)?;
    let saved_losses = losses.len();
    let saved_given_up = given_up.len();
    let code = EdrawingsLossCode::ModelObjectInvalid.kind();
    let sources: BTreeSet<u64> = tree
        .objects
        .values()
        .filter_map(|stored| match stored.object {
            Object::Instance(instance) => Some(instance.source),
            Object::Shell(_) => None,
        })
        .collect();
    let mut unplaced_slots = 0usize;
    for slot in &structure.orphan_slots {
        let Some(stored) = tree
            .objects
            .get(slot)
            .filter(|_| !sources.contains(&u64::from(*slot)))
        else {
            unplaced_slots += 1;
            continue;
        };
        given_up.push(give_up_span(
            ctx,
            &tree,
            OBJECT_PART,
            stored.span,
            Cause::Undecoded,
            CodecError::malformed(format_args!(
                "{code}: the shell slot that places the object lies outside every library body"
            )),
        )?);
    }
    if unplaced_slots > 0 {
        losses.push(EdrawingsLossCode::ModelObjectInvalid.note(format!(
            "{unplaced_slots} shell slots lie outside every library body and were not transferred"
        )));
    }
    for (id, span) in &tree.duplicate_objects {
        given_up.push(give_up_span(
            ctx,
            &tree,
            OBJECT_PART,
            *span,
            Cause::Unreadable,
            CodecError::malformed(format_args!(
                "{code}: an earlier object has the id {id}, and the decode keeps the earlier object"
            )),
        )?);
    }
    if tree.duplicate_object_overflow > 0 {
        losses.push(EdrawingsLossCode::ModelObjectInvalid.note(format!(
            "{} additional repeated objects exceeded the individual report cap and were skipped",
            tree.duplicate_object_overflow
        )));
    }
    if let Some((offset, reason)) = tree.unparsed_trailer {
        losses.push(EdrawingsLossCode::StreamTrailingBytes.note(format!(
            "the trailing user-data block at byte {offset} was not parsed ({reason}); earlier \
             records were kept"
        )));
    }
    let mut claimed = ClaimedSide::default();
    let transferred = emit::emit(
        ctx,
        &emit::EmitInputs {
            tree: &tree,
            structure: &structure,
            materials_xml,
        },
        ir,
        &mut claimed,
        losses,
        given_up,
    )?;
    if let Some(error) = tree.stop {
        if !transferred {
            losses.truncate(saved_losses);
            given_up.truncate(saved_given_up);
            return Ok(Err((
                error.cause,
                CodecError::malformed(format_args!("the model stream walk stopped: {error}")),
            )));
        }
        let end = tree.stream.len();
        let start = error.offset.min(end);
        given_up.push(give_up_span(
            ctx,
            &tree,
            TAIL_PART,
            Span { start, end },
            error.cause,
            CodecError::malformed(format_args!("the model stream walk stopped: {error}")),
        )?);
    }
    annotations::apply(ctx, &tree, &structure, ir, &mut claimed, losses)?;
    let annotation_objects = tree.annotation_object_count(&claimed.objects);
    if annotation_objects > 0 {
        losses.push(EdrawingsLossCode::AnnotationNotTransferred.note(format!(
            "{annotation_objects} geometry and image side objects were read and not transferred \
             (EDR-18)"
        )));
    }
    ir.finalize();
    Ok(Ok(transferred))
}
