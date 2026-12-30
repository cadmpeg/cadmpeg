// SPDX-License-Identifier: Apache-2.0
//! The records of a parameter a timeline item owns (f3d.md §3.1, "Owned
//! parameters", "Sketch dimensions" and §3.1's parameter record forms): the
//! 104-byte scalar owner with its paired part, the parameter in the
//! discriminated form of its type version 8, and the owner's 58-byte
//! parameter companion.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::CodecError;

use super::super::base_feature::timestamp_table;
use super::super::frames::DesignRecords;
use super::super::parameters::OwnedParameter;
use super::super::shapes::ParameterShape;
use super::super::types;
use super::sketches::OWNER_COLLECTION;
use super::{Context, PARAMETER_COLLECTION, PARAMETER_DISCRIMINATOR};
use crate::design::decode::parameters::DRIVEN_FLAG;
use crate::layout::design_parameter_discriminated_text_expression_trailer as trailer;

const DRIVEN_FLAG_OFFSET: usize = trailer::FLAGS + DRIVEN_FLAG;

/// The expression trailer of a parameter of the written type version 8
/// (f3d.md §3.1): zero bytes, with the second flag byte, the driven flag,
/// `1` in the parameter of a driven dimension (f3d-open-items.md DR-144).
fn expression_trailer(driven: bool) -> [u8; trailer::LEN] {
    let mut bytes = [0; trailer::LEN];
    bytes[DRIVEN_FLAG_OFFSET] = u8::from(driven);
    bytes
}

pub(super) struct Owned<'a> {
    pub(super) owner: u32,
    pub(super) parameter: u32,
    pub(super) companion: u32,
    pub(super) scope: u32,
    pub(super) local: u32,
    pub(super) kind: &'a str,
    pub(super) value: &'a OwnedParameter,
    pub(super) driven: bool,
}

pub(super) fn write(
    ctx: &Context<'_>,
    out: &mut DesignRecords,
    owned: &Owned<'_>,
) -> Result<(), CodecError> {
    let &Owned {
        owner,
        parameter,
        companion,
        scope,
        local,
        kind,
        value,
        driven,
    } = owned;
    out.record(&ctx.class(types::PARAMETER_OWNER.guid)?, owner)
        .zeros(8)
        .byte(1)
        .u32(1)
        .reference(scope)
        .u32(local)
        .byte(0)
        .f64(value.value)
        .reference(parameter)
        .u64(u64::from(value.ordinal))
        .reference(scope)
        .raw(&[1, 0, 0])
        .reference(companion)
        .byte(0)
        .reference(scope)
        .header(&ctx.class(types::DATA_MODEL_OBJECT.guid)?, owner)
        .zeros(8)
        .reference(OWNER_COLLECTION);
    out.parameter(&ParameterShape {
        class: &ctx.class(types::PARAMETER.guid)?,
        record: parameter,
        discriminator: PARAMETER_DISCRIMINATOR.code(),
        comment: value.comment.as_deref().unwrap_or_default(),
        ordinal: value.ordinal,
        owner: Some(owner),
        expression: &value.expression,
        trailer: &expression_trailer(driven),
        kind,
        unit: value.unit.name(),
        name: &value.name,
        value: value.value,
        collection: PARAMETER_COLLECTION,
    })?;
    timestamp_table(
        out,
        &ctx.class(types::RECORD_TIMESTAMPS.guid)?,
        companion,
        false,
        &[],
        (owner, ctx.values.stamps.scope),
    )
}
